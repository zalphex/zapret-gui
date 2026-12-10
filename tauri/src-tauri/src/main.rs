#![windows_subsystem = "windows"]
mod api;
mod config;
mod engine;
mod host;
mod login;
mod maintenance;
mod migration;
mod package;
mod probe;
mod proxy_tray;
mod storage;
mod strategy;
#[cfg(test)]
mod tests;
mod updates;

use anyhow::Result;
use engine::{lock, Engine};
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;
use std::{fs, thread};
use storage::{Component, Layout};
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

#[tauri::command]
async fn snapshot(app: AppHandle) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        api::state(&app).snapshot().map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn execute(app: AppHandle, action: api::Action) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        api::run(&api::state(&app), &app, action).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
async fn measure(app: AppHandle) -> Result<Vec<probe::Reading>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        api::state(&app).measure().map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
fn cancel(app: AppHandle) {
    api::state(&app).cancel.store(true, Ordering::Release);
}
#[tauri::command]
fn chrome(app: AppHandle, button: String) -> Result<(), String> {
    let w = app.get_webview_window("main").ok_or("Окно закрыто")?;
    match button.as_str() {
        "minimize" => w.minimize(),
        "maximize" => {
            if w.is_maximized().unwrap_or(false) {
                w.unmaximize()
            } else {
                w.maximize()
            }
        }
        "close" => w.close(),
        _ => return Err("Нет такой кнопки".into()),
    }
    .map_err(|e| e.to_string())
}
fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
fn tray(app: &mut tauri::App) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text("open", "Открыть zapretGUI")
        .text("settings", "Настройки")
        .separator()
        .text("probe", "Проверить связь")
        .text("zap", "Запустить zapret")
        .text("stop_zap", "Остановить zapret")
        .text("tg", "Запустить TG WS Proxy")
        .text("stop_tg", "Остановить TG WS Proxy")
        .text("connect", "Подключить Telegram")
        .separator()
        .text("quit", "Выход")
        .build()?;
    TrayIconBuilder::with_id("control")
        .icon(app.default_window_icon().unwrap().clone())
        .tooltip("zapretGUI 3.0.0")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if id == "open" || id == "settings" {
                show(app);
                if id == "settings" {
                    let _ = app.emit("navigate", "settings");
                }
                return;
            }
            let app = app.clone();
            let id = id.to_owned();
            thread::spawn(move || {
                let e = api::state(&app);
                use api::Action::*;
                let action = match id.as_str() {
                    "zap" => Start {
                        component: Component::Zapret,
                    },
                    "tg" => Start {
                        component: Component::Telegram,
                    },
                    "stop_zap" => Stop {
                        component: Component::Zapret,
                    },
                    "stop_tg" => Stop {
                        component: Component::Telegram,
                    },
                    "connect" => OpenTelegram,
                    "quit" => Quit,
                    "probe" => {
                        show(&app);
                        let _ = e.measure();
                        let _ = app.emit("refresh", ());
                        return;
                    }
                    _ => return,
                };
                if let Err(err) = api::run(&e, &app, action) {
                    show(&app);
                    let _ = app.emit("notice", format!("{err:#}"));
                }
                let _ = app.emit("refresh", ());
            });
        })
        .build(app)?;
    Ok(())
}
fn run() -> Result<()> {
    let l = Layout::current()?;
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if let [mode, root] = args.as_slice() {
        if [
            "--migrate-v2",
            "--enable-login",
            "--remove-login",
            "--open-panel",
            "--open-legacy-update",
        ]
        .iter()
        .any(|k| mode == *k)
        {
            let dest = Layout::at(std::path::PathBuf::from(root));
            anyhow::ensure!(
                dest.root.is_absolute() && dest.root.join(".zapretGUI-3.install").is_file(),
                "Папка установки не распознана"
            );
            if mode == "--migrate-v2" {
                return migration::install(&dest);
            }
            if mode == "--open-panel" || mode == "--open-legacy-update" {
                return host::open_from_setup(&dest.root, mode == "--open-legacy-update");
            }
            return host::set_login_for(&dest.root.join("zapretGUI.exe"), mode == "--enable-login");
        }
    }
    let login = has("--login");
    let from_v2 = has("--from-v2");
    let Some(_instance) = host::instance(has("--handoff"), login)? else {
        return Ok(());
    };
    let writable = l.init().and_then(|_| {
        let test = l
            .temp()
            .join(format!(".access-{:x}", rand::random::<u64>()));
        storage::atomic(&test, b"")?;
        fs::remove_file(test)?;
        Ok(())
    });
    if let Err(e) = writable {
        if !host::admin()
            && e.chain()
                .filter_map(|s| s.downcast_ref::<std::io::Error>())
                .any(|x| x.kind() == std::io::ErrorKind::PermissionDenied)
        {
            host::elevate(login)?;
            return Ok(());
        }
        return Err(e);
    }
    l.configure_environment();
    let run_migration = host::migrate_run_key();
    let e = Arc::new(Engine::new(l)?);
    if let Err(err) = run_migration {
        e.report("info", format!("Автозапуск · {err:#}"));
    }
    let settings = lock(&e.settings).clone();
    if login && !settings.login {
        return Ok(());
    }
    if !host::admin()
        && (!login || settings.login_zapret)
        && storage::engine(&e.l.component(Component::Zapret)).is_file()
        && e.origin(Component::Zapret) == "stopped"
    {
        // A portable directory is never used as an unattended elevated task.
        if host::elevate(login).is_ok() {
            return Ok(());
        }
    }
    let hidden = login && settings.login_hidden;
    let _legacy = if from_v2 {
        Some(migration::hold_legacy()?)
    } else {
        None
    };
    tauri::Builder::default()
        .manage(e.clone())
        .invoke_handler(tauri::generate_handler![
            snapshot, execute, measure, cancel, chrome
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let startup = e.clone();
            let startup_handle = handle.clone();
            let started = thread::spawn(move || {
                let _ = startup.operation("Запуск компонентов", || {
                    startup.startup(login);
                    Ok(())
                });
                let _ = startup_handle.emit("refresh", ());
            });
            let window =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title(host::TITLE)
                    .inner_size(1150., 790.)
                    .min_inner_size(720., 540.)
                    .center()
                    .decorations(false)
                    .theme(Some(tauri::Theme::Dark))
                    .background_color(tauri::window::Color(0, 0, 0, 255))
                    .visible(!hidden)
                    .focused(!login)
                    .data_directory(e.l.webview())
                    .disable_drag_drop_handler()
                    .on_navigation(|url| {
                        matches!(url.scheme(), "http" | "https")
                            && url.host_str() == Some("tauri.localhost")
                            || url.scheme() == "tauri" && url.host_str() == Some("localhost")
                    })
                    .build()?;
            let app_handle = app.handle().clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let engine = api::state(&app_handle);
                    if lock(&engine.settings).tray {
                        api.prevent_close();
                        if let Some(w) = app_handle.get_webview_window("main") {
                            let _ = w.hide();
                        }
                    } else if let Err(e) = engine.quit() {
                        api.prevent_close();
                        let _ = app_handle.emit("notice", e.to_string());
                    } else {
                        app_handle.exit(0);
                    }
                }
            });
            tray(app)?;
            e.report("info", "Панель запущена");
            if from_v2 {
                app.manage(migration::ready_marker()?);
            }
            let worker = e.clone();
            thread::spawn(move || {
                let _ = started.join();
                if !hidden {
                    let _ = worker.measure();
                    let _ = handle.emit("refresh", ());
                }
                let mut tick = 0u32;
                loop {
                    thread::sleep(Duration::from_secs(60));
                    tick = tick.wrapping_add(1);
                    if tick % 15 == 0
                        && !worker.busy()
                        && lock(&worker.settings).autocheck
                        && worker.managed(Component::Zapret)
                    {
                        let _ =
                            worker.operation("Автопроверка конфигурации", || worker.background());
                    }
                    if tick % 360 == (if login { 5 } else { 1 })
                        && Component::ALL
                            .iter()
                            .any(|c| storage::binary(&worker.l.component(*c), *c).is_file())
                    {
                        if let Ok(_versions) = api::check_components(&worker) {
                            let _ = handle.emit("refresh", ());
                        }
                    }
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())?;
    Ok(())
}
fn main() {
    if let Err(err) = run() {
        host::message(&format!("Не удалось открыть zapretGUI.\n\n{err:#}"));
        std::process::exit(1);
    }
}
