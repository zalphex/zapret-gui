use super::*;
use anyhow::ensure;
use std::{sync::mpsc, time::Instant};
use tauri::Listener;
use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::*};

fn exercise(w: tauri::WebviewWindow, engine: &Engine) -> Result<()> {
    let hwnd = w.hwnd()?.0;
    let scale = w.scale_factor()?;
    let mut rect = RECT::default();
    ensure!(unsafe { GetWindowRect(hwnd, &mut rect) } != 0);
    let hit = |x: i32| -> Result<u32> {
        let y = rect.top + (20. * scale) as i32;
        let point = ((y as u16 as usize) << 16) | x as u16 as usize;
        let mut value = 0;
        ensure!(
            unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_NCHITTEST,
                    0,
                    point as isize,
                    SMTO_ABORTIFHUNG,
                    500,
                    &mut value,
                )
            } != 0,
            "window stopped processing messages"
        );
        Ok(value as u32)
    };
    let close = || -> Result<()> {
        ensure!(unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, SC_CLOSE as usize, 0) } != 0);
        Ok(())
    };
    let visible = |expected: bool| -> Result<()> {
        let start = Instant::now();
        while (unsafe { IsWindowVisible(hwnd) } != 0) != expected {
            ensure!(
                start.elapsed() < Duration::from_secs(1),
                "expected visible={expected}"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    };
    let start = Instant::now();
    loop {
        let (tx, rx) = mpsc::channel();
        w.eval_with_callback(
            "document.querySelector('#view')?.getAttribute('aria-busy') === 'false'",
            move |v| {
                let _ = tx.send(v);
            },
        )?;
        if rx.recv_timeout(Duration::from_secs(2))? == "true" {
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "panel did not render"
        );
        thread::sleep(Duration::from_millis(50));
    }

    // Keep both the operation gate and renderer occupied. Only the native window
    // can process these actions before the script finishes.
    engine.operation("Проверка окна", || {
        let (started, ready) = mpsc::channel();
        let (finished, done) = mpsc::channel();
        w.app_handle().once("test-renderer-busy", move |_| {
            let _ = started.send(());
        });
        w.eval_with_callback(
            r#"document.querySelector('#modal').showModal();
               window.__TAURI__.event.emit('test-renderer-busy');
               const until = performance.now() + 2000;
               while (performance.now() < until) {}
               document.querySelector('#modal').open"#,
            move |v| {
                let _ = finished.send(v);
            },
        )?;
        ready.recv_timeout(Duration::from_secs(3))?;
        let start = Instant::now();
        ensure!(
            hit((rect.left + rect.right) / 2)? == HTCAPTION,
            "no native drag region"
        );
        ensure!(
            hit(rect.right - (25. * scale) as i32)? == HTCLOSE,
            "no native close button"
        );
        let target = tauri::PhysicalPosition::new(rect.left + 12, rect.top + 8);
        w.set_position(target)?;
        ensure!(w.outer_position()? == target, "window did not move");
        for _ in 0..3 {
            close()?;
            visible(false)?;
            w.show()?;
            visible(true)?;
        }
        ensure!(done.try_recv().is_err(), "window waited for WebView2");
        println!(
            "Native caption, move and 3 close/restore cycles: {:?}",
            start.elapsed()
        );
        ensure!(
            done.recv_timeout(Duration::from_secs(4))? == "true",
            "dialog was not open"
        );
        Ok(())
    })?;
    engine.operation("Отключить трей", || {
        engine.settings_change(|s| s.tray = false)
    })?;
    close()
}

#[test]
#[ignore = "Requires an interactive Windows desktop with WebView2"]
fn native_caption_and_close_work_while_renderer_is_busy() -> Result<()> {
    let fixture = Fixture::new();
    let engine = Arc::new(Engine::new(fixture.0.clone())?);
    let (tx, rx) = mpsc::channel();
    let (stop, watchdog) = mpsc::channel();
    let app = tauri::Builder::default()
        .any_thread()
        .manage(engine.clone())
        .invoke_handler(tauri::generate_handler![snapshot, execute, measure, cancel])
        .setup(move |app| {
            let w = main_window(app, &engine.l, false, true)?;
            let handle = app.handle().clone();
            thread::spawn(move || {
                let result = exercise(w, &engine);
                let failed = result.is_err();
                let _ = tx.send(result);
                if failed || watchdog.recv_timeout(Duration::from_secs(5)).is_err() {
                    handle.exit(1);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())?;
    let code = app.run_return(|_, _| {});
    let _ = stop.send(());
    rx.recv_timeout(Duration::from_secs(2))??;
    ensure!(code == 0, "closing without tray did not exit");
    Ok(())
}
