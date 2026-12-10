use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

pub fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Component {
    Zapret,
    Telegram,
}
impl Component {
    pub const ALL: [Self; 2] = [Self::Zapret, Self::Telegram];
    pub fn folder(self) -> &'static str {
        match self {
            Self::Zapret => "Zapret",
            Self::Telegram => "TG",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Zapret => "zapret",
            Self::Telegram => "TG WS Proxy",
        }
    }
    pub fn names(self) -> &'static [&'static str] {
        match self {
            Self::Zapret => &["winws.exe", "winws2.exe"],
            Self::Telegram => &["TgWsProxy_windows.exe"],
        }
    }
    pub fn repo(self) -> &'static str {
        match self {
            Self::Zapret => "zapret-discord-youtube",
            Self::Telegram => "tg-ws-proxy",
        }
    }
}

#[derive(Clone)]
pub struct Layout {
    pub root: PathBuf,
    pub data: PathBuf,
}
impl Layout {
    pub fn at(root: PathBuf) -> Self {
        Self {
            data: root.join("zapretGUI-data"),
            root,
        }
    }
    pub fn current() -> Result<Self> {
        let exe = std::env::current_exe()?;
        Ok(Self::at(
            exe.parent()
                .context("У EXE нет родительской папки")?
                .to_owned(),
        ))
    }
    pub fn init(&self) -> Result<()> {
        for p in [
            &self.data,
            &self.components(),
            &self.temp(),
            &self.webview(),
            &self.logs(),
        ] {
            reject_link(p)?;
            fs::create_dir_all(p)
                .with_context(|| format!("Нет доступа к папке {}", p.display()))?;
        }
        Ok(())
    }
    pub fn components(&self) -> PathBuf {
        self.data.join("components")
    }
    pub fn component(&self, c: Component) -> PathBuf {
        self.components().join(c.folder())
    }
    pub fn temp(&self) -> PathBuf {
        self.data.join("temp")
    }
    pub fn webview(&self) -> PathBuf {
        self.data.join("WebView2")
    }
    pub fn logs(&self) -> PathBuf {
        self.data.join("logs")
    }
    pub fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
    }
    pub fn log_file(&self) -> PathBuf {
        self.logs().join("panel.log")
    }
    pub fn probe_config(&self) -> PathBuf {
        self.component(Component::Telegram)
            .join("TgWsProxy_data")
            .join("config.json")
    }
    pub fn configure_environment(&self) {
        for key in ["TEMP", "TMP", "TMPDIR"] {
            std::env::set_var(key, self.temp());
        }
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", self.webview());
    }
}

pub fn reject_link(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_attributes() & 0x400 != 0 => {
            bail!("Обнаружена ссылка: {}", path.display())
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub fn protected_tree(path: &Path) -> Result<()> {
    reject_link(path)?;
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            protected_tree(&entry?.path())?;
        }
    }
    Ok(())
}
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    reject_link(from)?;
    if from.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        fs::copy(from, to)?;
    }
    Ok(())
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("Некорректный путь")?;
    fs::create_dir_all(dir)?;
    reject_link(path)?;
    let tmp = dir.join(format!(".write-{:016x}.tmp", rand::random::<u64>()));
    let result = (|| -> Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if unsafe {
            MoveFileExW(
                wide(tmp.as_os_str()).as_ptr(),
                wide(path.as_os_str()).as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    atomic(path, &serde_json::to_vec_pretty(value)?)
}
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_reader(File::open(path)?)
        .with_context(|| format!("Не удалось прочитать {}", path.display()))
}
pub fn digest(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}
pub fn engine(dir: &Path) -> PathBuf {
    let modern = dir.join("bin").join("winws2.exe");
    if modern.is_file() {
        modern
    } else {
        dir.join("bin").join("winws.exe")
    }
}
pub fn binary(dir: &Path, c: Component) -> PathBuf {
    match c {
        Component::Zapret => engine(dir),
        Component::Telegram => dir.join(c.names()[0]),
    }
}
pub fn version(dir: &Path) -> String {
    fs::read_to_string(dir.join(".version"))
        .unwrap_or_default()
        .trim()
        .to_owned()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub strategy: String,
    pub profile: String,
    pub tray: bool,
    pub login: bool,
    pub login_hidden: bool,
    pub login_zapret: bool,
    pub login_telegram: bool,
    pub autocheck: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            strategy: "general.bat".into(),
            profile: "Standard".into(),
            tray: true,
            login: false,
            login_hidden: true,
            login_zapret: true,
            login_telegram: true,
            autocheck: false,
        }
    }
}
impl Settings {
    pub fn load(l: &Layout) -> Result<Self> {
        if l.settings().is_file() {
            read_json(&l.settings())
        } else {
            Ok(Self::default())
        }
    }
    pub fn selection(&self, c: Component) -> &str {
        match c {
            Component::Zapret => &self.strategy,
            Component::Telegram => &self.profile,
        }
    }
    pub fn select(&mut self, c: Component, name: &str) {
        match c {
            Component::Zapret => self.strategy = name.into(),
            Component::Telegram => self.profile = name.into(),
        }
    }
}
