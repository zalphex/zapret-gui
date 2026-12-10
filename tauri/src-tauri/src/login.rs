use crate::host;
use anyhow::{ensure, Context, Result};
use std::{io, path::Path, ptr::null_mut};
use windows::{
    core::{Interface, BSTR},
    Win32::{
        Foundation::RPC_E_CHANGED_MODE,
        System::{Com::*, TaskScheduler::*, Variant::VARIANT},
    },
};
use windows_sys::Win32::{
    Foundation::{LocalFree, ERROR_INSUFFICIENT_BUFFER},
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
        TOKEN_USER,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

fn user_sid() -> Result<String> {
    let mut raw = null_mut();
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let _token = host::handle(raw)?;
        let mut size = 0;
        GetTokenInformation(raw, TokenUser, null_mut(), 0, &mut size);
        ensure!(
            size > 0
                && io::Error::last_os_error().raw_os_error()
                    == Some(ERROR_INSUFFICIENT_BUFFER as i32),
            "Не удалось определить учётную запись Windows"
        );
        let mut data = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
        if GetTokenInformation(raw, TokenUser, data.as_mut_ptr().cast(), size, &mut size) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let mut sid = null_mut();
        if ConvertSidToStringSidW((*(data.as_ptr().cast::<TOKEN_USER>())).User.Sid, &mut sid) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let value = windows::core::PCWSTR(sid).to_string();
        LocalFree(sid.cast());
        Ok(value?)
    }
}

pub(crate) struct Apartment(bool);
impl Apartment {
    pub fn enter() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr != RPC_E_CHANGED_MODE {
            hr.ok()?;
        }
        Ok(Self(hr.is_ok()))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}
pub struct Scheduler {
    root: ITaskFolder,
    service: ITaskService,
    sid: String,
    _apartment: Apartment,
}
impl Scheduler {
    pub fn open() -> Result<Self> {
        unsafe {
            let apartment = Apartment::enter()?;
            let service: ITaskService =
                CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let empty = VARIANT::default();
            service.Connect(&empty, &empty, &empty, &empty)?;
            Ok(Self {
                root: service.GetFolder(&BSTR::from("\\"))?,
                service,
                sid: user_sid()?,
                _apartment: apartment,
            })
        }
    }
    pub fn name(&self) -> String {
        format!("Zalphex.zapretGUI.3-{}", self.sid)
    }
    fn task(&self, name: &str) -> Result<Option<IRegisteredTask>> {
        match unsafe { self.root.GetTask(&BSTR::from(name)) } {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.code() == windows::core::HRESULT::from_win32(2) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn matches(task: &IRegisteredTask, exe: &Path, args: &str) -> Result<bool> {
        unsafe {
            let actions = task.Definition()?.Actions()?;
            let mut count = 0;
            actions.Count(&mut count)?;
            if count != 1 {
                return Ok(false);
            }
            let Ok(action) = actions.get_Item(1)?.cast::<IExecAction>() else {
                return Ok(false);
            };
            let (mut path, mut arguments) = (BSTR::default(), BSTR::default());
            action.Path(&mut path)?;
            action.Arguments(&mut arguments)?;
            Ok(path
                .to_string()
                .eq_ignore_ascii_case(&exe.to_string_lossy())
                && arguments.to_string() == args)
        }
    }
    pub fn enabled(&self, name: &str, exe: &Path, args: &str) -> Result<bool> {
        let Some(t) = self.task(name)? else {
            return Ok(false);
        };
        Ok(Self::matches(&t, exe, args)? && unsafe { t.Enabled()?.as_bool() })
    }
    pub fn set(&self, name: &str, exe: &Path, on: bool) -> Result<()> {
        if let Some(t) = self.task(name)? {
            if !Self::matches(&t, exe, "--login")? {
                ensure!(
                    !on,
                    "Автозапуск уже принадлежит другой папке zapretGUI. Отключи его в той копии"
                );
                return Ok(());
            }
            if !on {
                unsafe {
                    self.root.DeleteTask(&BSTR::from(name), 0)?;
                }
            }
        }
        if !on {
            return Ok(());
        }
        unsafe {
            let def = self.service.NewTask(0)?;
            let user = BSTR::from(self.sid.as_str());
            let principal = def.Principal()?;
            principal.SetUserId(&user)?;
            principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
            // The chosen installation folder can be writable by the interactive user.
            principal.SetRunLevel(TASK_RUNLEVEL_LUA)?;
            let settings = def.Settings()?;
            settings.SetPriority(7)?;
            settings.SetMultipleInstances(TASK_INSTANCES_IGNORE_NEW)?;
            settings.SetStopIfGoingOnBatteries(false.into())?;
            settings.SetDisallowStartIfOnBatteries(false.into())?;
            settings.SetExecutionTimeLimit(&BSTR::from("PT0S"))?;
            let trigger: ILogonTrigger = def.Triggers()?.Create(TASK_TRIGGER_LOGON)?.cast()?;
            trigger.SetUserId(&user)?;
            let action: IExecAction = def.Actions()?.Create(TASK_ACTION_EXEC)?.cast()?;
            action.SetPath(&BSTR::from(exe.to_string_lossy().as_ref()))?;
            action.SetArguments(&BSTR::from("--login"))?;
            action.SetWorkingDirectory(&BSTR::from(
                exe.parent()
                    .context("У EXE нет папки")?
                    .to_string_lossy()
                    .as_ref(),
            ))?;
            let empty = VARIANT::default();
            self.root.RegisterTaskDefinition(
                &BSTR::from(name),
                &def,
                TASK_CREATE_OR_UPDATE.0,
                &VARIANT::from(user),
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )?;
        }
        Ok(())
    }
    pub fn legacy(&self, root: &Path) -> Result<Option<IRegisteredTask>> {
        if let Some(t) = self.task(&format!("zapret-GUI-{}", self.sid))? {
            if Self::matches(&t, &root.join("Desktop/zapretgui-tray.exe"), "")?
                && unsafe { t.Enabled()?.as_bool() }
            {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Registers and removes one uniquely named test task in Windows Task Scheduler"]
    fn logon_task_is_immediate_limited_and_owned_by_its_exe() -> Result<()> {
        let s = Scheduler::open()?;
        let name = format!("Zalphex.zapretGUI.QA-{:016x}", rand::random::<u64>());
        let exe = std::env::current_exe()?;
        s.set(&name, &exe, true)?;
        let result = (|| -> Result<()> {
            assert!(s.enabled(&name, &exe, "--login")?);
            s.set(&name, Path::new(r"C:\unrelated.exe"), false)?;
            assert!(s.enabled(&name, &exe, "--login")?);
            let t = s.task(&name)?.unwrap();
            unsafe {
                let xml = t.Xml()?.to_string();
                assert!(
                    xml.contains("<LogonTrigger>")
                        && !xml.contains("<Delay>")
                        && xml.contains("--login")
                );
                let def = t.Definition()?;
                let mut level = TASK_RUNLEVEL_HIGHEST;
                def.Principal()?.RunLevel(&mut level)?;
                assert_eq!(level, TASK_RUNLEVEL_LUA);
                let mut priority = 0;
                def.Settings()?.Priority(&mut priority)?;
                assert_eq!(priority, 7);
            }
            Ok(())
        })();
        s.set(&name, &exe, false)?;
        assert!(s.task(&name)?.is_none());
        result
    }
}
