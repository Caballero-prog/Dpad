//! Updates (docs/plan.md, step 9). Dpad asks GitHub once when it starts, if
//! "Look for updates" is on. An update is installed only when asked, and only
//! if it is signed with Dpad's own key (its public half is in tauri.conf.json).

use crate::game::OpenGame;
use crate::settings::Settings;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

/// The update found, until it is installed.
#[derive(Default)]
pub struct Found(Mutex<Option<Update>>);

/// The newer version on GitHub, e.g. "1.3.0"; `None` if there is none, or if
/// looking is turned off. Not being able to look is no problem: `None`.
#[tauri::command]
pub async fn find_update(
    app: AppHandle,
    found: State<'_, Found>,
) -> Result<Option<String>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    if !Settings::load(&dir).updates {
        return Ok(None);
    }
    let update = match app.updater().map_err(|e| e.to_string())?.check().await {
        Ok(update) => update,
        Err(e) => {
            tracing::info!("Can't look for updates: {e}");
            return Ok(None);
        }
    };
    let version = update.as_ref().map(|update| update.version.clone());
    if let Some(version) = &version {
        tracing::info!("Update found: {version}");
    }
    *found.0.lock().unwrap() = update;
    Ok(version)
}

/// Downloads and installs the update found; Dpad then starts again as the
/// new version. Fails with a sentence to show.
#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    found: State<'_, Found>,
    open: State<'_, OpenGame>,
) -> Result<(), String> {
    if open.game().is_some() {
        return Err("Leave the game first.".into());
    }
    let update = found
        .0
        .lock()
        .unwrap()
        .take()
        .ok_or("There is no update to install.")?;
    tracing::info!("Installing {}", update.version);
    if let Err(e) = update.download_and_install(|_, _| {}, || {}).await {
        tracing::warn!("The update failed: {e}");
        // It can be tried again.
        *found.0.lock().unwrap() = Some(update);
        return Err("Dpad couldn't update. Check the internet connection and try again.".into());
    }
    app.restart()
}
