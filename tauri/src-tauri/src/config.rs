use crate::storage::{self, Component, Layout};
use anyhow::{bail, ensure, Context, Result};
use rand::{rngs::OsRng, RngCore};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
pub const LISTS: [&str; 4] = [
    "list-general-user.txt",
    "list-exclude-user.txt",
    "ipset-all.txt",
    "ipset-exclude-user.txt",
];
pub const PROFILES: [&str; 3] = ["Standard", "CF без HTTP/2", "Без CF"];
const EMPTY_IP: &str = "203.0.113.113/32";
pub const LIMIT: u64 = 8 * 1024 * 1024;

pub fn ensure_proxy(l: &Layout) -> Result<()> {
    let path = l.probe_config();
    if !path.exists() {
        let mut key = [0u8; 16];
        OsRng.fill_bytes(&mut key);
        storage::json(
            &path,
            &json!({"host":"127.0.0.1","port":1443,"secret":hex::encode(key),"cfproxy":true,"h2":true,"language":"ru","appearance":"dark","autostart":false,"check_updates":false}),
        )?;
    }
    crate::probe::proxy_endpoint(l)?;
    for marker in [".first_run_done_mtproto", ".ipv6_warned"] {
        let path = path.with_file_name(marker);
        if !path.exists() {
            storage::atomic(&path, b"")?;
        }
    }
    Ok(())
}
pub fn proxy_profile(l: &Layout, name: &str) -> Result<()> {
    ensure!(PROFILES.contains(&name), "Неизвестный профиль");
    ensure_proxy(l)?;
    let path = l.probe_config();
    let mut cfg: Value = storage::read_json(&path)?;
    cfg["cfproxy"] = json!(name != PROFILES[2]);
    cfg["h2"] = json!(name == PROFILES[0]);
    storage::json(&path, &cfg)
}
pub fn set_proxy_fields(l: &Layout, port: u16, secret: &str) -> Result<()> {
    ensure!(
        port > 0 && secret.len() == 32 && secret.bytes().all(|c| c.is_ascii_hexdigit()),
        "Нужен порт 1–65535 и ключ из 32 hex-символов"
    );
    ensure_proxy(l)?;
    let path = l.probe_config();
    let mut cfg: Value = storage::read_json(&path)?;
    cfg["port"] = json!(port);
    cfg["secret"] = json!(secret.to_ascii_lowercase());
    storage::json(&path, &cfg)
}
pub fn lists(l: &Layout) -> PathBuf {
    l.component(Component::Zapret).join("lists")
}
pub fn init_lists(dir: &Path) -> Result<()> {
    for name in LISTS.iter().filter(|n| n.ends_with("-user.txt")) {
        let p = dir.join("lists").join(name);
        if !p.exists() {
            storage::atomic(
                &p,
                if name.starts_with("ipset") {
                    b"203.0.113.113/32\r\n"
                } else {
                    b"domain.example.abc\r\n"
                },
            )?;
        }
    }
    Ok(())
}
pub fn limited(path: &Path) -> Result<Option<Vec<u8>>> {
    if !path.exists() {
        return Ok(None);
    }
    storage::reject_link(path)?;
    ensure!(path.metadata()?.len() <= LIMIT, "Файл превышает 8 МБ");
    Ok(Some(fs::read(path)?))
}
pub fn mode(path: &Path) -> Result<&'static str> {
    let bytes = limited(path)?.unwrap_or_default();
    if bytes.is_empty() {
        return Ok("any");
    }
    if String::from_utf8_lossy(&bytes)
        .lines()
        .any(|s| s.trim() == EMPTY_IP)
    {
        Ok("none")
    } else {
        Ok("loaded")
    }
}
#[derive(Serialize)]
pub struct Edit {
    pub name: String,
    pub text: String,
    pub token: String,
    pub inactive: bool,
    #[serde(skip)]
    pub path: PathBuf,
}
pub fn list(l: &Layout, name: &str) -> Result<Edit> {
    ensure!(LISTS.contains(&name), "Неизвестный список");
    let dir = lists(l);
    ensure!(dir.is_dir(), "Сначала установи zapret");
    let active = dir.join(name);
    let inactive = name == LISTS[2] && mode(&active)? != "loaded";
    let path = if inactive {
        dir.join("ipset-all.txt.backup")
    } else {
        active
    };
    let bytes = limited(&path)?;
    let token = format!(
        "{}:{}",
        inactive,
        bytes
            .as_ref()
            .map(|b| storage::digest(b))
            .unwrap_or_else(|| "missing".into())
    );
    let text = String::from_utf8(bytes.unwrap_or_default())
        .context("Нужен список UTF-8")?
        .trim_start_matches('\u{feff}')
        .to_owned();
    Ok(Edit {
        name: name.into(),
        text,
        token,
        inactive,
        path,
    })
}
pub fn encode(name: &str, text: &str) -> Result<Vec<u8>> {
    ensure!(
        text.len() <= LIMIT as usize && !text.contains('\0'),
        "Некорректный размер или содержимое списка"
    );
    let ip = name.starts_with("ipset");
    let mut count = 0;
    for (i, s) in text.lines().enumerate() {
        let v = s.split('#').next().unwrap_or("").trim();
        if v.is_empty() {
            continue;
        }
        let valid = if ip {
            let (a, p) = v.split_once('/').map_or((v, None), |(a, b)| (a, Some(b)));
            a.parse::<IpAddr>().is_ok_and(|addr| {
                p.is_none_or(|s| {
                    s.parse::<u8>()
                        .is_ok_and(|n| n <= if addr.is_ipv4() { 32 } else { 128 })
                })
            })
        } else {
            v.len() <= 253
                && v.split('.').all(|s| {
                    !s.is_empty()
                        && s.len() <= 63
                        && !s.starts_with('-')
                        && !s.ends_with('-')
                        && s.chars().all(|c| c.is_alphanumeric() || c == '-')
                })
        };
        ensure!(valid, "Проверь строку {}: {v}", i + 1);
        ensure!(
            name != LISTS[2] || v != EMPTY_IP,
            "Для отключения IPSet выбери режим «Выключен»"
        );
        count += 1;
    }
    let mut norm = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim_end_matches('\n')
        .replace('\n', "\r\n");
    if count == 0 {
        if name == LISTS[2] {
            bail!("Добавь хотя бы один IP или подсеть")
        }
        if !norm.is_empty() {
            norm.push_str("\r\n")
        }
        norm.push_str(if ip { EMPTY_IP } else { "domain.example.abc" });
    }
    norm.push_str("\r\n");
    ensure!(norm.len() <= LIMIT as usize, "Список превышает 8 МБ");
    Ok(norm.into_bytes())
}
pub fn samples(dir: &Path) -> Vec<String> {
    let mut v = vec![];
    if let Ok(list) = fs::read_dir(dir.join("bin")) {
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().is_ok_and(|t| t.is_file())
                && name.to_lowercase().ends_with(".bin")
                && !name.to_uppercase().starts_with("ACTIVE_")
            {
                v.push(name)
            }
        }
    }
    v.sort();
    v
}
pub fn filter_files(l: &Layout) -> [PathBuf; 3] {
    let dir = l.component(Component::Zapret);
    [
        dir.join("utils/game_filter.enabled"),
        dir.join("lists/ipset-all.txt"),
        dir.join("lists/ipset-all.txt.backup"),
    ]
}
pub fn filters(l: &Layout, p: &crate::strategy::Ports, target: &str) -> Result<()> {
    ensure!(
        ["loaded", "none", "any"].contains(&target),
        "Некорректный режим IPSet"
    );
    p.validate()?;
    let [game, active, backup] = filter_files(l);
    let old = mode(&active)?;
    if old != target {
        if target == "loaded" {
            ensure!(
                mode(&backup)? == "loaded",
                "Сначала заполни или обнови список IP"
            );
        }
        if old == "loaded" {
            storage::atomic(&backup, &fs::read(&active)?)?;
        }
        let data = match target {
            "loaded" => limited(&backup)?.context("Отсутствует резервный список")?,
            "none" => format!("{EMPTY_IP}\r\n").into_bytes(),
            _ => vec![],
        };
        storage::atomic(&active, &data)?;
    }
    storage::atomic(&game, p.encoded().as_bytes())
}
