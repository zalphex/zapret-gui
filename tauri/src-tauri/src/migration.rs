use crate::{
    config, host,
    login::Scheduler,
    package::Stage,
    storage::{self, Component, Layout, Settings},
};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs,
    os::windows::io::OwnedHandle,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};
use winreg::{enums::*, RegKey};

const LEGACY_MUTEX: &str = r"Local\FlowPanel.Flowseal.Manager";
pub const READY: &str = r"Local\Zalphex.zapretGUI.Upgrade2.Ready";

pub fn legacy_root() -> Result<PathBuf> {
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath};
    let mut path = null_mut();
    unsafe {
        windows::core::HRESULT(SHGetKnownFolderPath(
            &FOLDERID_ProgramFiles,
            0,
            null_mut(),
            &mut path,
        ))
        .ok()?;
        let result = windows::core::PCWSTR(path).to_string();
        windows::Win32::System::Com::CoTaskMemFree(Some(path.cast()));
        Ok(PathBuf::from(result?).join("zapretgui"))
    }
}

fn preferences() -> Settings {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\zapretgui")
        .ok();
    let flag = |name, default| {
        key.as_ref()
            .and_then(|k| k.get_value::<u32, _>(name).ok())
            .map_or(default, |x| x != 0)
    };
    Settings {
        tray: flag("MinimizeToTray", true),
        login_hidden: flag("StartInTray", true),
        login_zapret: flag("StartAtLogonZapret", true),
        login_telegram: flag("StartAtLogonTG", true),
        autocheck: flag("AutoConfig", false),
        ..Settings::default()
    }
}

pub fn copy_data(dest: &Layout, old: &Path, mut prefs: Settings) -> Result<()> {
    storage::reject_link(&dest.root)?;
    storage::reject_link(&dest.data)?;
    if dest.settings().is_file() {
        Settings::load(dest)?; // A tested 3.0 installation takes precedence.
        return Ok(());
    }
    ensure!(
        !dest.data.exists() || fs::read_dir(&dest.data)?.next().is_none(),
        "В папке уже есть данные без settings.json. Выбери отдельную папку"
    );
    ensure!(old.is_dir(), "Не найдены данные zapretGUI 2.x");
    storage::reject_link(old)?;
    ensure!(
        !dest.root.canonicalize()?.starts_with(old.canonicalize()?),
        "Выбери папку за пределами установки 2.x"
    );
    let stage = Stage::in_dir(&dest.root)?;
    let staged = Layout::at(stage.dir.clone());
    staged.init()?;
    let state_path = old.join("state.json");
    let state: Value = if state_path.is_file() {
        storage::read_json(&state_path)?
    } else {
        Value::Null
    };
    for c in Component::ALL {
        let source = old.join(c.folder());
        if !source.is_dir() {
            continue;
        }
        let target = staged.component(c);
        storage::copy_tree(&source, &target).with_context(|| format!("Перенос {}", c.title()))?;
        if let Some(selected) = state[c.folder()].as_str() {
            prefs.select(c, selected);
        }
        if storage::binary(&target, c).is_file() {
            let version = state[format!("{}Version", c.folder())]
                .as_str()
                .unwrap_or("2.x");
            storage::atomic(&target.join(".version"), version.as_bytes())?;
            match c {
                Component::Telegram => config::ensure_proxy(&staged)?,
                Component::Zapret => config::init_lists(&target)?,
            }
        }
    }
    storage::json(&staged.settings(), &prefs)?;
    if dest.data.exists() {
        fs::remove_dir(&dest.data)?;
    } // Only succeeds for an empty directory.
    fs::rename(&staged.data, &dest.data)?;
    Ok(())
}

pub fn install(dest: &Layout) -> Result<()> {
    let root = legacy_root()?;
    let scheduler = Scheduler::open()?;
    let old_task = scheduler.legacy(&root)?;
    let mut prefs = preferences();
    prefs.login = old_task.is_some();
    copy_data(dest, &root, prefs)?;
    if let Some(old) = old_task {
        let exe = dest.root.join("zapretGUI.exe");
        let enabled = Settings::load(dest)?.login;
        let was = scheduler.enabled(&scheduler.name(), &exe, "--login")?;
        if enabled {
            host::set_login_for(&exe, true)?;
        }
        if let Err(error) = unsafe { old.SetEnabled(false.into()) } {
            if enabled && !was {
                host::set_login_for(&exe, false)?;
            }
            return Err(error.into());
        }
    }
    Ok(())
}

// 2.1.3 reopens its EXE after a successful update. Its single-instance check must see an owner.
pub fn hold_legacy() -> Result<OwnedHandle> {
    let name = storage::wide(OsStr::new(LEGACY_MUTEX));
    let guard = host::handle(unsafe { CreateMutexW(null(), 0, name.as_ptr()) })?;
    use std::os::windows::io::AsRawHandle;
    let wait = unsafe { WaitForSingleObject(guard.as_raw_handle(), 0) };
    ensure!(
        matches!(wait, WAIT_OBJECT_0 | WAIT_ABANDONED),
        "Закрой запущенную панель версии 2.x"
    );
    Ok(guard)
}
pub fn ready_marker() -> Result<OwnedHandle> {
    let name = storage::wide(OsStr::new(READY));
    host::handle(unsafe { CreateMutexW(null(), 0, name.as_ptr()) })
}
