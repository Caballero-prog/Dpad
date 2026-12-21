//! Dpad's settings: `settings.json` in Tauri's config folder
//! (`%APPDATA%\com.dpad.emulator`).

use crate::files;
use crate::game::OpenGame;
use crate::window;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State, WebviewWindow};

const FILE: &str = "settings.json";

/// One change at a time, so none is lost.
static CHANGING: Mutex<()> = Mutex::new(());

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub games_folder: Option<PathBuf>,
    /// 0 to 100.
    pub volume: u8,
    pub muted: bool,
    /// The dark look of Dpad itself.
    pub dark: bool,
    /// Ask GitHub for a newer Dpad when it starts.
    pub updates: bool,
    // Only the page uses the rest (src/settings/kept.svelte.ts).
    /// The order of the Library's games.
    sort: String,
    /// How the game's picture is drawn.
    look: String,
    /// How many times as fast fast-forward is.
    fast_forward: u8,
    /// The key for each button; without one, the usual one.
    keys: BTreeMap<String, String>,
    /// The same for the gamepad's buttons.
    pad: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            games_folder: None,
            volume: 100,
            muted: false,
            dark: false,
            updates: true,
            sort: "played".into(),
            look: "sharp".into(),
            fast_forward: 2,
            keys: BTreeMap::new(),
            pad: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The settings kept in `dir`; the defaults if there are none yet.
    pub fn load(dir: &Path) -> Self {
        Self::read(dir).unwrap_or_else(|e| {
            tracing::warn!("{FILE} can't be read ({e}); using the defaults");
            Self::default()
        })
    }

    fn read(dir: &Path) -> io::Result<Self> {
        let Some(text) = files::read(&dir.join(FILE))? else {
            return Ok(Self::default());
        };
        Ok(serde_json::from_slice(&text).unwrap_or_else(|e| {
            tracing::warn!("{FILE} is damaged ({e}); using the defaults");
            Self::default()
        }))
    }

    /// Changes the settings kept in `dir`; fails with a sentence to show. A
    /// file that can't be read now is left alone, not replaced by defaults.
    pub fn change(dir: &Path, change: impl FnOnce(&mut Self)) -> Result<(), String> {
        let _one = CHANGING.lock().unwrap();
        let keep = || {
            let mut settings = Self::read(dir)?;
            change(&mut settings);
            files::write(&dir.join(FILE), &serde_json::to_vec_pretty(&settings)?)
        };
        keep().map_err(|e: io::Error| {
            tracing::error!("Can't write the settings: {e}");
            "Dpad couldn't save its settings.".into()
        })
    }
}

fn change(app: &AppHandle, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Settings::change(&dir, change)
}

#[tauri::command(async)]
pub fn settings(app: AppHandle) -> Result<Settings, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Ok(Settings::load(&dir))
}

// Not `async`: these run on one thread, so the last change is the one kept.

#[tauri::command]
pub fn set_volume(volume: u8, app: AppHandle, open: State<OpenGame>) -> Result<(), String> {
    open.set_volume(volume);
    change(&app, |settings| settings.volume = volume)
}

#[tauri::command]
pub fn set_muted(muted: bool, app: AppHandle, open: State<OpenGame>) -> Result<(), String> {
    open.set_muted(muted);
    change(&app, |settings| settings.muted = muted)
}

#[tauri::command]
pub fn set_sort(sort: String, app: AppHandle) -> Result<(), String> {
    change(&app, |settings| settings.sort = sort)
}

#[tauri::command]
pub fn set_look(look: String, app: AppHandle) -> Result<(), String> {
    change(&app, |settings| settings.look = look)
}

#[tauri::command]
pub fn set_dark(dark: bool, app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    window::colour(&window, dark);
    change(&app, |settings| settings.dark = dark)
}

#[tauri::command]
pub fn set_updates(updates: bool, app: AppHandle) -> Result<(), String> {
    change(&app, |settings| settings.updates = updates)
}

#[tauri::command]
pub fn set_fast_forward(speed: u8, app: AppHandle) -> Result<(), String> {
    change(&app, |settings| settings.fast_forward = speed)
}

#[tauri::command]
pub fn set_keys(keys: BTreeMap<String, String>, app: AppHandle) -> Result<(), String> {
    change(&app, |settings| settings.keys = keys)
}

#[tauri::command]
pub fn set_pad(pad: BTreeMap<String, String>, app: AppHandle) -> Result<(), String> {
    change(&app, |settings| settings.pad = pad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_kept_and_leave_the_rest_alone() {
        let dir = std::env::temp_dir().join(format!("dpad-settings-{}", std::process::id()));
        assert_eq!(Settings::load(&dir), Settings::default());
        // A file from before there was a volume.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), r#"{"games_folder":"Games"}"#).unwrap();
        Settings::change(&dir, |s| s.volume = 40).unwrap();
        Settings::change(&dir, |s| {
            s.keys.insert("A".into(), "KeyC".into());
        })
        .unwrap();
        let kept = Settings::load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(kept.games_folder, Some("Games".into()));
        assert_eq!(kept.volume, 40);
        assert_eq!(kept.keys["A"], "KeyC");
    }
}
