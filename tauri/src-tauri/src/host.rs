use crate::storage::{wide, Component};
use anyhow::{bail, ensure, Context, Result};
use std::ffi::OsStr;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        Diagnostics::ToolHelp::*, JobObjects::*, SystemInformation::GetSystemDirectoryW,
        Threading::*,
    },
    UI::{
        Shell::{IsUserAnAdmin, ShellExecuteW},
        WindowsAndMessaging::*,
    },
};
use winreg::{enums::*, RegKey};

pub(crate) fn handle(raw: HANDLE) -> Result<OwnedHandle> {
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
pub fn admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}
pub fn sysdir() -> PathBuf {
    let mut buffer = [0u16; 32768];
    let size = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) };
    PathBuf::from(String::from_utf16_lossy(&buffer[..size as usize]))
}
pub const TITLE: &str = "zapretGUI 3";
pub const MUTEX: &str = r"Local\Zalphex.ZapretGUI.Tauri3";
pub fn instance(handoff: bool, background: bool) -> Result<Option<OwnedHandle>> {
    let deadline = Instant::now() + Duration::from_secs(if handoff { 12 } else { 0 });
    loop {
        let name = wide(OsStr::new(MUTEX));
        let mut raw = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        let error = unsafe { GetLastError() };
        let exists = error == ERROR_ALREADY_EXISTS || error == ERROR_ACCESS_DENIED;
        if raw.is_null() && error == ERROR_ACCESS_DENIED {
            raw = unsafe { OpenMutexW(0x00100000, 0, name.as_ptr()) };
        }
        let guard = handle(raw)?;
        if !exists {
            return Ok(Some(guard));
        }
        drop(guard);
        if Instant::now() >= deadline {
            if background {
                return Ok(None);
            }
            let title = wide(OsStr::new(TITLE));
            unsafe {
                let window = FindWindowW(null(), title.as_ptr());
                if !window.is_null() {
                    ShowWindow(window, SW_RESTORE);
                    SetForegroundWindow(window);
                }
            }
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(180));
    }
}
pub fn message(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(OsStr::new(text)).as_ptr(),
            wide(OsStr::new(TITLE)).as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
pub fn shell(verb: &str, target: &OsStr, args: Option<&str>) -> Result<()> {
    let v = wide(OsStr::new(verb));
    let f = wide(target);
    let a = args.map(|s| wide(OsStr::new(s)));
    let rc = unsafe {
        ShellExecuteW(
            null_mut(),
            v.as_ptr(),
            f.as_ptr(),
            a.as_ref().map_or(null(), |x| x.as_ptr()),
            null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        (rc as isize) > 32,
        "Windows не выполнила действие ({}).",
        rc as isize
    );
    Ok(())
}
pub fn elevate(login: bool) -> Result<()> {
    shell(
        "runas",
        std::env::current_exe()?.as_os_str(),
        Some(if std::env::args_os().any(|a| a == "--from-v2") {
            "--handoff --from-v2"
        } else if login {
            "--handoff --login"
        } else {
            "--handoff"
        }),
    )
}
pub fn open_from_setup(root: &Path, upgrade: bool) -> Result<()> {
    use windows::{
        core::{Interface, BSTR},
        Win32::{
            System::{Com::*, Variant::VARIANT},
            UI::Shell::*,
        },
    };
    let _apartment = crate::login::Apartment::enter()?;
    // Let the user's existing Explorer launch the app with its own token after elevated setup.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let desktop = windows.FindWindowSW(
            &VARIANT::from(0i32),
            &empty,
            SWC_DESKTOP,
            &mut 0,
            SWFO_NEEDDISPATCH,
        )?;
        let browser: IShellBrowser = desktop
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let dispatch: IDispatch = browser
            .QueryActiveShellView()?
            .GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch2 = dispatch
            .cast::<IShellFolderViewDual>()?
            .Application()?
            .cast()?;
        let file = BSTR::from(root.join("zapretGUI.exe").to_string_lossy().as_ref());
        let arg = VARIANT::from(BSTR::from(if upgrade { "--from-v2" } else { "" }));
        shell.ShellExecute(
            &file,
            &arg,
            &VARIANT::from(BSTR::from(root.to_string_lossy().as_ref())),
            &empty,
            &VARIANT::from(1i32),
        )?;
    }
    Ok(())
}
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "Zalphex.zapretGUI.3";
fn run_key_enabled(exe: &Path) -> bool {
    let val = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(RUN_NAME));
    val.is_ok_and(|v| v.eq_ignore_ascii_case(&format!("\"{}\" --login", exe.display())))
}
pub fn login_enabled() -> Result<bool> {
    let scheduler = crate::login::Scheduler::open()?;
    Ok(
        scheduler.enabled(&scheduler.name(), &std::env::current_exe()?, "--login")?
            || run_key_enabled(&std::env::current_exe()?),
    )
}
pub fn set_login(on: bool) -> Result<()> {
    set_login_for(&std::env::current_exe()?, on)
}
pub fn set_login_for(exe: &Path, on: bool) -> Result<()> {
    let scheduler = crate::login::Scheduler::open()?;
    scheduler.set(&scheduler.name(), exe, on)?;
    if run_key_enabled(exe) {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)?
            .delete_value(RUN_NAME)?;
    }
    Ok(())
}
pub fn migrate_run_key() -> Result<()> {
    if run_key_enabled(&std::env::current_exe()?) {
        set_login(true)?;
    }
    Ok(())
}
pub fn processes(c: Component) -> Result<Vec<u32>> {
    unsafe {
        let snap = handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0))?;
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = Vec::new();
        let mut ok = Process32FirstW(snap.as_raw_handle(), &mut entry);
        while ok != 0 {
            let len = entry
                .szExeFile
                .iter()
                .position(|v| *v == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if c.names().iter().any(|n| name.eq_ignore_ascii_case(n)) {
                found.push(entry.th32ProcessID);
            }
            ok = Process32NextW(snap.as_raw_handle(), &mut entry);
        }
        if GetLastError() != ERROR_NO_MORE_FILES {
            return Err(io::Error::last_os_error().into());
        }
        Ok(found)
    }
}

/// Each component and its descendants live in a private Windows job. Closing its
/// last handle stops only that component, including on an unexpected GUI exit.
pub struct Worker {
    job: OwnedHandle,
    process: OwnedHandle,
    pub pid: u32,
}
impl Worker {
    pub fn spawn(exe: &Path, args: &str, cwd: &Path) -> Result<Self> {
        let app = wide(exe.as_os_str());
        let dir = wide(cwd.as_os_str());
        let mut line = wide(OsStr::new(&format!("\"{}\" {args}", exe.display())));
        unsafe {
            let job = handle(CreateJobObjectW(null(), null()))?;
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                &limits as *const _ as _,
                size_of_val(&limits) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            let mut si: STARTUPINFOW = zeroed();
            si.cb = size_of_val(&si) as u32;
            let mut pi: PROCESS_INFORMATION = zeroed();
            if CreateProcessW(
                app.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                0,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                null(),
                dir.as_ptr(),
                &si,
                &mut pi,
            ) == 0
            {
                return Err(io::Error::last_os_error())
                    .with_context(|| format!("Запуск {}", exe.display()));
            }
            let process = handle(pi.hProcess)?;
            let primary = handle(pi.hThread)?;
            if AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) == 0 {
                let err = io::Error::last_os_error();
                TerminateProcess(process.as_raw_handle(), 1);
                return Err(err.into());
            }
            if ResumeThread(primary.as_raw_handle()) == u32::MAX {
                return Err(io::Error::last_os_error().into());
            }
            Ok(Self {
                job,
                process,
                pid: pi.dwProcessId,
            })
        }
    }
    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == WAIT_TIMEOUT }
    }
    pub fn stop(&self) -> Result<()> {
        if self.alive() {
            unsafe {
                if TerminateJobObject(self.job.as_raw_handle(), 0) == 0 {
                    return Err(io::Error::last_os_error().into());
                }
                if WaitForSingleObject(self.process.as_raw_handle(), 8000) != WAIT_OBJECT_0 {
                    bail!("Компонент не успел завершиться");
                }
            }
        }
        Ok(())
    }
}
pub fn process_image(pid: u32) -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        let process = handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))?;
        let mut path = vec![0u16; 32768];
        let mut size = path.len() as u32;
        if QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut size) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(std::ffi::OsString::from_wide(&path[..size as usize]).into())
    }
}
impl Worker {
    pub fn owns(&self, pid: u32) -> bool {
        if pid == self.pid {
            return true;
        }
        unsafe {
            let Ok(process) = handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)) else {
                return false;
            };
            let mut inside = 0;
            IsProcessInJob(
                process.as_raw_handle(),
                self.job.as_raw_handle(),
                &mut inside,
            ) != 0
                && inside != 0
        }
    }
}
pub fn listener_ours(port: u16, worker: &Worker) -> bool {
    listener_matches(port, |pid| worker.owns(pid))
}
pub fn listener_matches(port: u16, owns: impl Fn(u32) -> bool) -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;
    unsafe {
        let mut size = 0;
        GetExtendedTcpTable(
            null_mut(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        );
        if size < 4 {
            return false;
        }
        let mut storage = vec![0u32; (size as usize + 3) / 4];
        if GetExtendedTcpTable(
            storage.as_mut_ptr().cast(),
            &mut size,
            0,
            AF_INET as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        ) != 0
        {
            return false;
        }
        let count = storage[0] as usize;
        if count > (size as usize - 4) / size_of::<MIB_TCPROW_OWNER_PID>() {
            return false;
        }
        let rows = std::slice::from_raw_parts(
            storage.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(),
            count,
        );
        rows.iter().any(|row| {
            if u16::from_be(row.dwLocalPort as u16) != port {
                return false;
            }
            row.dwLocalAddr.to_ne_bytes() == [127, 0, 0, 1] && owns(row.dwOwningPid)
        })
    }
}
