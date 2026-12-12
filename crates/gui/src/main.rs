//! RichCopy GUI — Tauri v2 entry point.
//!
//! Architecture:
//!   - A `JobState` wrapped in `Mutex<Option<JobHandle>>` lives in Tauri app state.
//!   - Frontend calls `start_job(config_json)` → engine runs on a background thread.
//!   - Frontend polls `get_progress()` → receives `ProgressSnapshot` JSON.
//!   - Frontend calls `cancel_job()` → sets cancellation flag; engine exits cleanly.
//!   - A system tray icon is created at startup; the frontend updates its tooltip each poll.

mod commands;

use tauri::Manager;
use tracing_subscriber::EnvFilter;

use crate::commands::JobState;

fn main() {
    // Initialise logging; defaults to INFO unless RUST_LOG overrides.
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            app.manage(JobState::default());

            // ── System tray ──────────────────────────────────────────────
            {
                use tauri::tray::TrayIconBuilder;
                use tauri::image::Image;

                // Build a static-lifetime copy of the window icon for the tray.
                let icon = app
                    .default_window_icon()
                    .map(|img| {
                        Image::new_owned(img.rgba().to_vec(), img.width(), img.height())
                    })
                    .expect("app must have an icon configured in tauri.conf.json");

                TrayIconBuilder::with_id("main")
                    .icon(icon)
                    .tooltip("VideCopy — Idle")
                    .on_tray_icon_event(|tray, event| {
                        use tauri::tray::TrayIconEvent;
                        if matches!(event, TrayIconEvent::Click { .. }) {
                            if let Some(win) = tray.app_handle().get_webview_window("main") {
                                let _ = win.show();
                                let _ = win.set_focus();
                            }
                        }
                    })
                    .build(app)?;
            }

            #[cfg(debug_assertions)]
            if let Some(win) = app.get_webview_window("main") {
                win.open_devtools();
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::start_job,
            commands::get_progress,
            commands::cancel_job,
            commands::pause_job,
            commands::resume_job,
            commands::get_queue_items,
            commands::get_recent_completions,
            commands::retry_item,
            commands::update_tray_tooltip,
            commands::list_profiles,
            commands::pick_folder,
            commands::save_profile,
            commands::load_profile,
            commands::delete_profile,
        ])
        .run(tauri::generate_context!())
        .expect("error running RichCopy GUI");
}
