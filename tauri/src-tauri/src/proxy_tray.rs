use crate::host::Worker;
use std::mem::{size_of, zeroed};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::{
        Shell::{Shell_NotifyIconW, NIM_DELETE, NOTIFYICONDATAW},
        WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowThreadProcessId},
    },
};

pub fn watch(worker: &Arc<Worker>) {
    let proxy = Arc::downgrade(worker);
    thread::spawn(move || {
        let started = Instant::now();
        loop {
            let Some(worker) = proxy.upgrade() else {
                return;
            };
            if !worker.alive() {
                return;
            }
            // EnumWindows calls back synchronously while this job is still alive.
            unsafe { EnumWindows(Some(remove_proxy_icon), Arc::as_ptr(&worker) as LPARAM) };
            drop(worker);

            // pystray registers after starting its listener and re-adds its icon
            // when Explorer recreates the taskbar.
            let delay = if started.elapsed() < Duration::from_secs(20) {
                Duration::from_millis(200)
            } else {
                Duration::from_secs(2)
            };
            thread::sleep(delay);
        }
    });
}

fn pystray_id(class: &str) -> Option<u32> {
    let id = class
        .strip_prefix("TgWsProxy")?
        .strip_suffix("SystemTrayIcon")?;
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // The class embeds a pointer-sized Python id. Windows stores a UINT.
    id.parse::<u64>().ok().map(|value| value as u32)
}

unsafe extern "system" fn remove_proxy_icon(window: HWND, context: LPARAM) -> i32 {
    let mut name = [0u16; 128];
    let length = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32);
    let Some(id) = pystray_id(&String::from_utf16_lossy(&name[..length as usize])) else {
        return 1;
    };
    let worker = &*(context as *const Worker);
    let mut pid = 0;
    if GetWindowThreadProcessId(window, &mut pid) != 0 && worker.owns(pid) {
        let mut icon: NOTIFYICONDATAW = zeroed();
        icon.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        icon.hWnd = window;
        icon.uID = id;
        if Shell_NotifyIconW(NIM_DELETE, &icon) == 0 && id != 0 {
            // pystray 0.19.5 passes hID in ctypes and leaves the real uID at zero.
            icon.uID = 0;
            Shell_NotifyIconW(NIM_DELETE, &icon);
        }
    }
    1
}
