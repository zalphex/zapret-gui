use crate::{
    package,
    storage::{self, Layout},
};
use anyhow::{ensure, Result};
use serde::Deserialize;
use std::io::Read;
use std::path::PathBuf;
const BASE: &str = "https://raw.githubusercontent.com/zalphex/zapret-gui/main/release/";
#[derive(Deserialize, serde::Serialize)]
pub struct Update {
    pub version: String,
    pub sha256: String,
    pub changes: String,
}
pub fn available() -> Result<Option<Update>> {
    let info: Update = serde_json::from_str(&package::text(
        &package::client()?,
        &format!("{BASE}update.json"),
        128 * 1024,
    )?)?;
    let v = info
        .version
        .split('.')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    ensure!(
        v.len() == 3
            && info.sha256.len() == 64
            && info.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "Неверный манифест обновления"
    );
    let local = env!("CARGO_PKG_VERSION")
        .split('.')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(if v[0] == local[0] && v > local {
        Some(info)
    } else {
        None
    })
}
pub fn download(l: &Layout, expected: &str) -> Result<PathBuf> {
    let info = available()?.ok_or_else(|| anyhow::anyhow!("Обновление уже недоступно"))?;
    ensure!(
        info.version == expected,
        "Версия изменилась, проверь обновления ещё раз"
    );
    let limit = 128 * 1024 * 1024;
    let mut data = vec![];
    package::client()?
        .get(format!("{BASE}zapretgui_Setup_x64.exe"))
        .send()?
        .error_for_status()?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    ensure!(
        (data.len() as u64) <= limit
            && data.starts_with(b"MZ")
            && storage::digest(&data).eq_ignore_ascii_case(&info.sha256),
        "Не совпала контрольная сумма установщика"
    );
    let path = l.temp().join(format!(
        "zapretGUI-{}-{:x}-setup.exe",
        info.version,
        rand::random::<u64>()
    ));
    storage::atomic(&path, &data)?;
    if let Err(error) = verify_installer(&path, &info.version) {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}
fn verify_installer(path: &std::path::Path, expected: &str) -> Result<()> {
    use crate::storage::wide;
    use std::{
        ffi::OsStr,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let path = wide(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        ensure!(
            size > 0 && size <= 1024 * 1024,
            "Нет сведений о версии установщика"
        );
        let mut block = vec![0u32; (size as usize + 3) / 4];
        ensure!(
            GetFileVersionInfoW(path.as_ptr(), 0, size, block.as_mut_ptr().cast()) != 0,
            "Не удалось проверить ресурсы EXE"
        );
        let query = |field: &str| -> Option<(*const u16, usize)> {
            let key = wide(OsStr::new(field));
            let mut ptr = null_mut();
            let mut len = 0;
            if VerQueryValueW(block.as_ptr().cast(), key.as_ptr(), &mut ptr, &mut len) == 0
                || ptr == null_mut()
                || len == 0
            {
                return None;
            }
            Some((ptr.cast::<u16>(), len as usize))
        };
        let (table, bytes) = query(r"\VarFileInfo\Translation").unwrap_or((null(), 0));
        ensure!(bytes >= 4, "Нет языковой таблицы установщика");
        let mut matched = false;
        for pair in std::slice::from_raw_parts(table, bytes / 2).chunks_exact(2) {
            let value = |name: &str| -> Option<String> {
                let key = format!(r"\StringFileInfo\{:04x}{:04x}\{}", pair[0], pair[1], name);
                let (p, n) = query(&key)?;
                Some(
                    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
                        .trim_end_matches('\0')
                        .into(),
                )
            };
            if value("ProductName").is_some_and(|s| s.eq_ignore_ascii_case("zapretgui"))
                && value("FileVersion").as_deref() == Some(expected)
            {
                matched = true;
                break;
            }
        }
        ensure!(
            matched,
            "Версия или имя продукта EXE не совпадает с манифестом"
        );
    }
    Ok(())
}
