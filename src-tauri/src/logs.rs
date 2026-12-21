//! Logs: one file a day in Tauri's log folder
//! (`%LOCALAPPDATA%\com.dpad.emulator\logs`), the last 7 kept. They stay on
//! this PC. A crash is logged with where it happened.

use crate::files;
use std::path::Path;
use tauri::{AppHandle, Manager};
use time::OffsetDateTime;
use time::macros::format_description;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::prelude::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Shows the folder with the logs.
#[tauri::command(async)]
pub fn open_logs(app: AppHandle) -> Result<(), String> {
    let show = || {
        files::open_folder(&app.path().app_log_dir()?)?;
        tauri::Result::Ok(())
    };
    show().map_err(|e| {
        tracing::warn!("Can't show the logs: {e}");
        "Dpad can't open its logs.".into()
    })
}

/// Starts every line with the local time and the app's version.
struct TimeAndVersion;

impl FormatTime for TimeAndVersion {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        let time = OffsetDateTime::now_local()
            .unwrap_or_else(|_| OffsetDateTime::now_utc())
            .format(format_description!(
                "[year]-[month]-[day] [hour]:[minute]:[second]"
            ))
            .unwrap_or_default();
        write!(w, "{time} v{VERSION}")
    }
}

/// Starts logging to files in `dir`, and to the terminal in dev. If the
/// folder can't be made, logging goes on without files.
pub fn init(dir: &Path) {
    let files = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("dpad")
        .filename_suffix("log")
        .max_log_files(7)
        .build(dir);
    let (files, error) = match files {
        Ok(files) => (Some(files), None),
        Err(e) => (None, Some(e)),
    };
    tracing_subscriber::registry()
        .with(files.map(|files| {
            tracing_subscriber::fmt::layer()
                .with_writer(files)
                .with_ansi(false)
                .with_timer(TimeAndVersion)
        }))
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_timer(TimeAndVersion),
        )
        .with(LevelFilter::INFO)
        .init();
    if let Some(e) = error {
        tracing::error!("Can't write log files to {}: {e}", dir.display());
    }

    std::panic::set_hook(Box::new(|info| {
        let trace = std::backtrace::Backtrace::force_capture();
        tracing::error!("Crash: {info}\n{trace}");
    }));
    tracing::info!("Dpad {VERSION} started");
}
