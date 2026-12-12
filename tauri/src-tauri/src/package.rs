use crate::storage::{self, Component, Layout};
use anyhow::{bail, ensure, Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MB: u64 = 1024 * 1024;
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
pub struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}
pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("zapretGUI/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(150))
        .build()?)
}
pub fn text(client: &Client, url: &str, limit: u64) -> Result<String> {
    let response = client.get(url).send()?.error_for_status()?;
    let mut data = vec![];
    response.take(limit + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "Слишком большой ответ сервера");
    Ok(String::from_utf8(data)?
        .trim_start_matches('\u{feff}')
        .to_owned())
}
pub fn latest(client: &Client, c: Component) -> Result<(String, Asset)> {
    let repo = c.repo();
    let url = format!("https://api.github.com/repos/Flowseal/{repo}/releases/latest");
    let r: Release = serde_json::from_str(&text(client, &url, 4 * MB)?)?;
    let mut assets = r.assets.into_iter().filter(|a| match c {
        Component::Zapret => {
            a.name.starts_with("zapret-discord-youtube-")
                && a.name.ends_with(".zip")
                && a.name
                    .bytes()
                    .all(|v| v.is_ascii_alphanumeric() || b"-_.".contains(&v))
        }
        Component::Telegram => a.name == c.names()[0],
    });
    let a = assets
        .next()
        .context("В релизе отсутствует файл для Windows x64")?;
    ensure!(
        assets.next().is_none() && a.size > 0 && a.size <= 250 * MB,
        "Неоднозначный или слишком большой пакет"
    );
    ensure!(
        a.browser_download_url.starts_with(&format!(
            "https://github.com/Flowseal/{repo}/releases/download/"
        )),
        "Неизвестный источник пакета"
    );
    Ok((r.tag_name, a))
}
pub struct Stage {
    pub dir: PathBuf,
    pub ready: PathBuf,
}
impl Stage {
    pub fn new(l: &Layout) -> Result<Self> {
        Self::in_dir(&l.temp())
    }
    pub fn in_dir(parent: &Path) -> Result<Self> {
        let dir = parent.join(format!("package-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir)?;
        Ok(Self {
            ready: dir.join("ready"),
            dir,
        })
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
fn valid_segment(s: &str) -> bool {
    let base = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !(s.is_empty()
        || s == "."
        || s == ".."
        || s.ends_with(['.', ' '])
        || s.chars().any(|c| c.is_control() || "<>:\"|?*".contains(c))
        || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str())
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base[3..].chars().count() == 1
            && "0123456789¹²³".contains(&base[3..])))
}
pub fn extract(file: &Path, out: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(file)?)?;
    ensure!(archive.len() <= 15000, "Слишком много файлов");
    let mut total = 0u64;
    fs::create_dir(out)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().replace('\\', "/");
        let directory = name.ends_with('/');
        let relative = name.trim_end_matches('/');
        ensure!(
            relative.split('/').all(valid_segment)
                && entry.unix_mode().map_or(true, |m| m & 0o170000 != 0o120000),
            "Некорректный путь в ZIP"
        );
        total = total
            .checked_add(entry.size())
            .context("Некорректный размер ZIP")?;
        ensure!(total <= 512 * MB, "Слишком большой архив");
        let p = out.join(relative);
        if directory {
            fs::create_dir_all(p)?;
        } else {
            fs::create_dir_all(p.parent().context("Некорректный путь")?)?;
            let mut f = OpenOptions::new().create_new(true).write(true).open(p)?;
            let expected = entry.size();
            ensure!(
                io::copy(&mut (&mut entry).take(expected + 1), &mut f)? == expected,
                "Неверный размер файла в ZIP"
            );
        }
    }
    Ok(())
}
const INDEX: &str = ".zapretgui-strategies.json";
pub fn prepare(l: &Layout, c: Component, ver: &str, a: Asset, client: &Client) -> Result<Stage> {
    use sha2::{Digest, Sha256};
    let stage = Stage::new(l)?;
    let file = stage.dir.join("asset");
    let mut resp = client
        .get(&a.browser_download_url)
        .send()?
        .error_for_status()?;
    let mut dst = File::create(&file)?;
    let mut sha = Sha256::new();
    let mut size = 0;
    let mut buf = [0u8; 65536];
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= a.size, "Превышен размер пакета");
        sha.update(&buf[..n]);
        dst.write_all(&buf[..n])?;
    }
    dst.sync_all()?;
    drop(dst);
    ensure!(size == a.size, "Загрузка прервалась");
    if let Some(hash) = a.digest.filter(|s| !s.is_empty()) {
        ensure!(
            format!("sha256:{}", hex::encode(sha.finalize())).eq_ignore_ascii_case(&hash),
            "Не совпала контрольная сумма пакета"
        );
    }
    if c == Component::Telegram {
        fs::create_dir(&stage.ready)?;
        fs::rename(file, stage.ready.join(c.names()[0]))?;
    } else {
        let unpack = stage.dir.join("unpack");
        extract(&file, &unpack)?;
        let mut dirs = vec![unpack.clone()];
        for e in fs::read_dir(&unpack)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                dirs.push(e.path());
            }
        }
        let mut matches = dirs.into_iter().filter(|p| {
            storage::engine(p).is_file()
                && p.join("service.bat").is_file()
                && p.join("general.bat").is_file()
                && p.join("lists").is_dir()
        });
        let root = matches.next().context("Не найдена папка zapret в архиве")?;
        ensure!(matches.next().is_none(), "Неоднозначная структура ZIP");
        fs::rename(root, &stage.ready)?;
        let mut hashes = BTreeMap::new();
        for name in crate::strategy::names(&stage.ready) {
            hashes.insert(
                name.clone(),
                storage::digest(&fs::read(stage.ready.join(name))?),
            );
        }
        storage::json(&stage.ready.join(INDEX), &hashes)?;
    }
    storage::atomic(&stage.ready.join(".version"), ver.as_bytes())?;
    Ok(stage)
}
pub fn preserve(live: &Path, ready: &Path, c: Component) -> Result<()> {
    if !live.is_dir() {
        return Ok(());
    }
    storage::protected_tree(live)?;
    if c == Component::Telegram {
        let cfg = live.join("TgWsProxy_data");
        if cfg.is_dir() {
            storage::copy_tree(&cfg, &ready.join("TgWsProxy_data"))?
        }
        return Ok(());
    }
    for sub in ["lists", "utils", "bin"] {
        let old = live.join(sub);
        if !old.is_dir() {
            continue;
        }
        for e in fs::read_dir(old)? {
            let e = e?;
            let name = e.file_name();
            let n = name.to_string_lossy().to_lowercase();
            if e.file_type()?.is_file()
                && ((n.contains("-user") && n.ends_with(".txt"))
                    || n.starts_with("ipset-all.txt")
                    || [
                        "game_filter.enabled",
                        "youtube_ws.enabled",
                        "check_updates.enabled",
                        "active_game_udp.bin",
                        "active_discord_udp.bin",
                    ]
                    .contains(&n.as_str()))
            {
                fs::create_dir_all(ready.join(sub))?;
                fs::copy(e.path(), ready.join(sub).join(name))?;
            }
        }
    }
    let previous = live.join("previous-strategies");
    if previous.is_dir() {
        storage::copy_tree(&previous, &ready.join("previous-strategies"))?;
    }
    let hashes: BTreeMap<String, String> = if live.join(INDEX).is_file() {
        storage::read_json(&live.join(INDEX))?
    } else {
        Default::default()
    };
    let changed_engine = storage::engine(live).file_name() != storage::engine(ready).file_name();
    for name in crate::strategy::names(live) {
        let src = live.join(&name);
        if hashes.get(&name) == Some(&storage::digest(&fs::read(&src)?)) {
            continue;
        }
        let mut dest = ready.to_owned();
        if changed_engine {
            dest = dest
                .join("previous-strategies")
                .join(format!("{:016x}", rand::random::<u64>()));
        }
        fs::create_dir_all(&dest)?;
        fs::copy(src, dest.join(&name))?;
    }
    Ok(())
}
pub fn legacy() -> Option<PathBuf> {
    std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(PathBuf::from)
        .map(|p| p.join("zapretgui"))
        .filter(|p| {
            Component::ALL
                .iter()
                .any(|c| storage::binary(&p.join(c.folder()), *c).is_file())
        })
}
pub fn stage_legacy(l: &Layout, c: Component) -> Result<(Stage, Option<String>)> {
    let root = legacy().context("Установка 2.x не найдена")?;
    let source = root.join(c.folder());
    ensure!(
        storage::binary(&source, c).is_file(),
        "Компонент отсутствует в версии 2.x"
    );
    let live = l.component(c);
    ensure!(!live.exists(), "Компонент 3.0 уже установлен");
    let stage = Stage::new(l)?;
    storage::copy_tree(&source, &stage.ready)?;
    let old: serde_json::Value = if root.join("state.json").is_file() {
        storage::read_json(&root.join("state.json"))?
    } else {
        Default::default()
    };
    let key = if c == Component::Zapret {
        "Zapret"
    } else {
        "TG"
    };
    let v = old[format!("{key}Version")].as_str().unwrap_or("2.x");
    storage::atomic(&stage.ready.join(".version"), v.as_bytes())?;
    Ok((stage, old[key].as_str().map(str::to_owned)))
}
pub fn recover(l: &Layout) -> Result<()> {
    for c in Component::ALL {
        let live = l.component(c);
        let previous = l.components().join(format!("{}.previous", c.folder()));
        if previous.exists() {
            if live.exists() {
                // Keep both generations until recovery completed.
                let saved = l.temp().join(format!(
                    "interrupted-{}-{:016x}",
                    c.folder(),
                    rand::random::<u64>()
                ));
                fs::rename(&live, saved)?;
            }
            fs::rename(previous, live)?;
        }
    }
    Ok(())
}
pub fn require_installed(l: &Layout, c: Component) -> Result<()> {
    if !storage::binary(&l.component(c), c).is_file() {
        bail!("Сначала установи {}", c.title())
    }
    Ok(())
}
