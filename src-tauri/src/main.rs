// No extra console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backups;
mod files;
mod game;
mod library;
mod link;
mod logs;
mod pad;
mod settings;
mod sound;
mod states;
mod update;
mod window;

use std::time::Duration;
use tauri::{Manager, WindowEvent};

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            library::library,
            library::cover,
            library::pick_folder,
            library::use_folder,
            library::open_games_folder,
            library::rename_game,
            library::pick_cover,
            library::reset_cover,
            library::saved,
            library::open_save_folder,
            library::show_game_file,
            library::delete_save,
            library::earlier_saves,
            library::restore_save,
            game::open_game,
            game::close_game,
            game::set_buttons,
            game::set_paused,
            game::set_speed,
            link::link_host,
            link::link_cancel,
            link::link_look,
            link::link_join,
            link::unplug,
            settings::settings,
            settings::set_volume,
            settings::set_muted,
            settings::set_sort,
            settings::set_look,
            settings::set_dark,
            settings::set_fast_forward,
            settings::set_updates,
            settings::set_keys,
            settings::set_pad,
            logs::open_logs,
            pad::pad,
            states::states,
            states::state_picture,
            states::save_state,
            states::load_state,
            update::find_update,
            update::install_update,
            window::fit_window,
            window::set_full_screen
        ])
        .on_window_event(|window, event| {
            // Closing Dpad leaves the game first, so it is saved.
            if let WindowEvent::CloseRequested { api, .. } = event
                && !window.state::<game::OpenGame>().leave_to_close()
            {
                api.prevent_close();
            }
        })
        .manage(game::OpenGame::default())
        .manage(window::GameWindow::default())
        .manage(pad::Now::default())
        .manage(update::Found::default())
        .setup(|app| {
            logs::init(&app.path().app_log_dir()?);
            pad::start(app.handle().clone());
            // The page shows the window once it has drawn (src/App.svelte). In
            // case it never does: a window that never appears is worse than
            // a blank one.
            let window = app.get_webview_window("main").expect("the main window");
            let settings = settings::Settings::load(&app.path().app_config_dir()?);
            window::colour(&window, settings.dark);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                if !window.is_visible().unwrap_or(true) {
                    tracing::warn!("The page didn't show the window in 3 s; showing it anyway");
                    let _ = window.show();
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Dpad");
}
