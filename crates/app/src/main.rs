#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod config;
mod core;
mod log;
mod secrets;
mod types;
mod updates;

use tauri::{Emitter as _, Manager as _};

use crate::core::{Core, Event, Timing};

fn main() {
    tauri::Builder::default()
        // Pierwsza wtyczka: druga kopia nadpisałaby konfigurację, więc tylko pokazuje okno.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        // Tylko dla Rusta: interfejs nie ma do niej uprawnień (`capabilities`).
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let path = app.path().app_config_dir()?.join("config.json");
            // Bez katalogu logów zostaje sama pamięć.
            let logs = app.path().app_log_dir().ok();
            let handle = app.handle().clone();
            let window = app.get_webview_window("main");
            app.manage(Core::start(
                path,
                Box::new(secrets::Keyring),
                Box::new(move |event| {
                    let sent = match event {
                        Event::Status(e) => handle.emit(types::EVENT_SERVER_STATUS, e),
                        Event::Machines(e) => handle.emit(types::EVENT_MACHINES_CHANGED, e),
                        Event::Storages(e) => handle.emit(types::EVENT_STORAGES_CHANGED, e),
                        Event::Tasks(e) => handle.emit(types::EVENT_TASKS_CHANGED, e),
                        Event::Log(e) => handle.emit(types::EVENT_APP_LOG, e),
                        Event::Upload(e) => handle.emit(types::EVENT_UPLOAD_PROGRESS, e),
                    };
                    if let Err(error) = sent {
                        eprintln!(
                            "{}",
                            i18n::tr!(
                                "rustypve: nie wysłano zdarzenia: {error}",
                                "rustypve: event not sent: {error}"
                            )
                        );
                    }
                }),
                Box::new(move || {
                    window.as_ref().is_some_and(|w| {
                        w.is_minimized().unwrap_or(false) || !w.is_visible().unwrap_or(true)
                    })
                }),
                Timing::default(),
                logs,
            ));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::server_probe,
            commands::server_add,
            commands::server_update,
            commands::server_remove,
            commands::server_accept_cert,
            commands::snapshot_get,
            commands::machine_details,
            commands::machine_history,
            commands::server_history,
            commands::machine_set_screen,
            commands::network_list,
            commands::confirm_prepare,
            commands::machine_power,
            commands::task_log,
            commands::app_log,
            commands::server_log,
            commands::snap_list,
            commands::snap_create,
            commands::backup_list,
            commands::backup_create,
            commands::backup_storage_get,
            commands::backup_storage_set,
            commands::machine_config,
            commands::machine_configure,
            commands::iso_list,
            commands::machine_clone,
            commands::migrate_options,
            commands::danger_prepare,
            commands::danger_run,
            commands::images_list,
            commands::image_upload,
            commands::image_upload_cancel,
            commands::image_url_info,
            commands::image_from_url,
            commands::template_catalog,
            commands::template_download,
            commands::image_delete_prepare,
            commands::image_delete,
            commands::machine_create,
            commands::ssh_profile,
            commands::ssh_save,
            commands::ssh_forget,
            commands::ssh_update_prepare,
            commands::ssh_open,
            commands::console_answer,
            commands::console_input,
            commands::console_resize,
            commands::console_close,
            commands::rdp_info,
            commands::rdp_open,
            commands::rdp_save,
            commands::term_open,
            commands::screens_open,
            commands::screens_visible,
            commands::vnc_open,
            commands::vnc_input,
            commands::vnc_ack,
            commands::screenshot_save,
            commands::network_status,
            commands::bridge_add,
            commands::network_prepare,
            commands::network_apply,
            commands::network_revert,
            commands::job_list,
            commands::job_create,
            commands::job_update,
            commands::lang_set,
            commands::about_get,
            commands::update_check,
            commands::update_open,
        ])
        .build(tauri::generate_context!())
        .expect("nie można uruchomić aplikacji")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event
                && let Some(core) = app.try_state::<std::sync::Arc<Core>>()
            {
                core.close_sessions(None);
            }
        });
}
