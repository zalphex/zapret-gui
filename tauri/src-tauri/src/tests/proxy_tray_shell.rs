use crate::{host::Worker, proxy_tray, storage::wide};
use std::{env, ffi::OsStr, fs, mem, path::Path, process, ptr, sync::Arc, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const TEST: &str = "tests::proxy_tray_shell::only_the_managed_proxy_loses_its_tray_icon";
const MARKER: &str = ".zapretgui-tray-test";
const ICON_MESSAGE: u32 = WM_APP + 1;

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, op: WPARAM, id: LPARAM) -> LRESULT {
    if msg != ICON_MESSAGE {
        return DefWindowProcW(hwnd, msg, op, id);
    }
    let mut icon: NOTIFYICONDATAW = mem::zeroed();
    icon.cbSize = mem::size_of_val(&icon) as u32;
    icon.hWnd = hwnd;
    icon.uID = id as u32;
    if op as u32 == NIM_ADD {
        icon.uFlags = NIF_ICON;
        icon.hIcon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
    }
    Shell_NotifyIconW(op as u32, &icon) as LRESULT
}

fn run_fixture() {
    // The distributed proxy has a launcher process and a child that owns the icon.
    if env::var_os("ZAPRETGUI_TRAY_TEST_CHILD").is_none() {
        assert!(process::Command::new(env::current_exe().unwrap())
            .args(["--exact", TEST, "--ignored"])
            .env("ZAPRETGUI_TRAY_TEST_CHILD", "1")
            .status()
            .unwrap()
            .success());
        return;
    }
    let pid = process::id();
    let name = wide(OsStr::new(&format!(
        "TgWsProxy{}SystemTrayIcon",
        (1u64 << 40) + u64::from(pid)
    )));
    unsafe {
        let mut class: WNDCLASSW = mem::zeroed();
        class.hInstance = GetModuleHandleW(ptr::null());
        class.lpfnWndProc = Some(window_proc);
        class.lpszClassName = name.as_ptr();
        assert_ne!(RegisterClassW(&class), 0);
        let hwnd = CreateWindowExW(
            0,
            name.as_ptr(),
            ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            class.hInstance,
            ptr::null(),
        );
        assert!(!hwnd.is_null());
        fs::write("window.tmp", format!("{} {pid}", hwnd as usize)).unwrap();
        fs::rename("window.tmp", "window").unwrap();
        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

struct TrayFixture {
    worker: Arc<Worker>,
    window: HWND,
    pid: u32,
}

impl TrayFixture {
    fn new(dir: &Path) -> Self {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join(MARKER), []).unwrap();
        let worker = Arc::new(
            Worker::spawn(
                &env::current_exe().unwrap(),
                &format!("--exact {TEST} --ignored"),
                dir,
            )
            .unwrap(),
        );
        for _ in 0..100 {
            if let Ok(ready) = fs::read_to_string(dir.join("window")) {
                let (window, pid) = ready.split_once(' ').unwrap();
                let pid: u32 = pid.parse().unwrap();
                assert!(worker.owns(pid) && pid != worker.pid);
                return Self {
                    worker,
                    window: window.parse::<usize>().unwrap() as HWND,
                    pid,
                };
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("Tray fixture window did not appear");
    }
    fn icon(&self, op: u32, id: u32) -> bool {
        let mut result = 0;
        unsafe {
            SendMessageTimeoutW(
                self.window,
                ICON_MESSAGE,
                op as usize,
                id as isize,
                SMTO_ABORTIFHUNG,
                2000,
                &mut result,
            ) != 0
                && result != 0
        }
    }
    fn wait_removed(&self, id: u32) {
        for _ in 0..100 {
            if !self.icon(NIM_MODIFY, id) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("Managed tray icon still registered");
    }
}
impl Drop for TrayFixture {
    fn drop(&mut self) {
        self.icon(NIM_DELETE, 0);
        self.icon(NIM_DELETE, self.pid);
        let _ = self.worker.stop();
    }
}

#[test]
#[ignore = "Requires an interactive Windows notification area"]
fn only_the_managed_proxy_loses_its_tray_icon() {
    if Path::new(MARKER).is_file() {
        run_fixture();
        return;
    }
    let dir = super::Fixture::new();
    let managed = TrayFixture::new(&dir.0.temp().join("managed"));
    let external = TrayFixture::new(&dir.0.temp().join("external"));
    assert!(external.icon(NIM_ADD, 0) && managed.icon(NIM_ADD, 0));
    assert!(managed.icon(NIM_MODIFY, 0));
    proxy_tray::watch(&managed.worker);
    managed.wait_removed(0);
    // Simulate re-registration by Explorer and also exercise the nonzero uID.
    for id in [0, managed.pid] {
        assert!(managed.icon(NIM_ADD, id));
        managed.wait_removed(id);
    }
    assert!(external.icon(NIM_MODIFY, 0) && managed.worker.alive());
}
