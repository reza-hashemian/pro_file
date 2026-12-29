// No console window next to the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod share;

use pro_file_files::{App, read_address};
use serde_json::Value;
use tauri::async_runtime::spawn_blocking;
use tauri::window::{Effect, EffectsBuilder};
use tauri::{Emitter, Manager, RunEvent, State, Theme, WebviewWindow, http};

#[tauri::command]
async fn call(app: State<'_, App>, name: String, input: Value) -> Result<Value, Value> {
    let app = app.inner().clone();
    // Disks can be slow or stuck; the window must keep moving meanwhile.
    spawn_blocking(move || app.call(&name, input))
        .await
        .map_err(|e| Value::String(e.to_string()))?
        .map_err(|e| serde_json::to_value(e).unwrap_or_default())
}

/// Blur behind the window. Linux has none; the window helps itself there.
#[tauri::command]
fn glass(window: WebviewWindow, on: bool, theme: Option<Theme>) -> Result<(), String> {
    if cfg!(target_os = "linux") {
        return Ok(());
    }
    let effect = if cfg!(target_os = "macos") {
        Effect::Sidebar
    } else {
        Effect::Acrylic
    };
    // Dark letters need light glass, also when the system itself is dark.
    let _ = window.set_theme(theme.filter(|_| on));
    let effects = on.then(|| EffectsBuilder::new().effect(effect).build());
    window.set_effects(effects).map_err(|e| e.to_string())
}

fn picture(app: &App, address: &str) -> http::Response<Vec<u8>> {
    let response = http::Response::builder();
    match app.picture(address) {
        Ok(picture) => response
            .header("content-type", picture.mime)
            .header("cache-control", "max-age=3600")
            .body(picture.bytes),
        Err(_) => response.status(404).body(Vec::new()),
    }
    .expect("valid headers")
}

/// Wayland lets a window come to the front only with the leave that the other
/// program was given for the click.
fn come_forward(window: &WebviewWindow, leave: &str) {
    #[cfg(target_os = "linux")]
    if !leave.is_empty() {
        let (own, leave) = (window.clone(), leave.to_owned());
        let _ = window.run_on_main_thread(move || {
            use gtk::prelude::GtkWindowExt;
            if let Ok(own) = own.gtk_window() {
                own.set_startup_id(&leave);
            }
        });
    }
    let _ = leave;
    let _ = window.unminimize();
    let _ = window.set_focus();
}

fn main() {
    // A second copy with more rights, that only reads a disk for a scan.
    #[cfg(windows)]
    if pro_file_files::disk_helper(std::env::args().skip(1)) {
        return;
    }
    let first = std::env::args_os()
        .nth(1)
        .and_then(|arg| read_address(&arg));
    // Windows says a moment later which files in the folder are meant, and does
    // not wait until the window is there.
    #[cfg(windows)]
    let choices = first
        .as_ref()
        .filter(|show| show.select.is_empty())
        .map(|show| pro_file_files::choices(&show.dir));
    tauri::Builder::default()
        .setup(move |tauri| {
            let handle = tauri.handle().clone();
            let cache = tauri.path().app_cache_dir()?.join("pictures");
            let app = App::new(cache, move |event| {
                // Another program asked for this, so the window has to be seen.
                if event["type"] == "show"
                    && let Some(window) = handle.get_webview_window("main")
                {
                    come_forward(&window, event["leave"].as_str().unwrap_or_default());
                }
                let _ = handle.emit("pro-file", event);
            });
            if let Some(show) = first {
                app.show(show);
            }
            #[cfg(windows)]
            if let Some(choices) = choices {
                app.show_choices(choices);
            }
            tauri.manage(app.clone());
            std::thread::spawn(move || app.answer_calls());
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("preview", |context, request, responder| {
            let app = context.app_handle().state::<App>().inner().clone();
            let uri = request.uri();
            let address = uri
                .path_and_query()
                .map_or_else(String::new, |p| p.as_str().to_owned());
            spawn_blocking(move || responder.respond(picture(&app, &address)));
        })
        .invoke_handler(tauri::generate_handler![
            call,
            glass,
            share::clipboard_read,
            share::clipboard_write,
            share::drag_out
        ])
        .build(tauri::generate_context!())
        .expect("the window could not be opened")
        .run(|handle, event| {
            if let RunEvent::Exit = event {
                handle.state::<App>().leave_docker();
            }
        });
}
