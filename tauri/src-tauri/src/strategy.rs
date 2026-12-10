use crate::storage::engine;
use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ports {
    pub mode: String,
    pub tcp: String,
    pub udp: String,
}
impl Default for Ports {
    fn default() -> Self {
        Self {
            mode: "disabled".into(),
            tcp: "1024-65535".into(),
            udp: "1024-65535".into(),
        }
    }
}
impl Ports {
    pub fn read(dir: &Path) -> Result<Self> {
        let mut p = Self::default();
        let path = dir.join("utils/game_filter.enabled");
        if path.is_file() {
            for line in fs::read_to_string(path)?.lines() {
                let s = line.trim();
                if let Some((key, value)) = s.split_once('=') {
                    match key {
                        "mode" => p.mode = value.into(),
                        "tcp" => p.tcp = value.into(),
                        "udp" => p.udp = value.into(),
                        _ => {}
                    }
                } else if ["disabled", "tcp", "udp", "all"].contains(&s) {
                    p.mode = s.into();
                }
            }
        }
        p.validate()?;
        Ok(p)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            ["disabled", "tcp", "udp", "all"].contains(&self.mode.as_str()),
            "Неизвестный игровой фильтр"
        );
        for range in [&self.tcp, &self.udp] {
            for item in range.split(',') {
                let (a, b) = item.split_once('-').unwrap_or((item, item));
                let parse = |s: &str| {
                    s.parse::<u16>()
                        .ok()
                        .filter(|v| *v > 0 && s.bytes().all(|c| c.is_ascii_digit()))
                };
                ensure!(
                    matches!((parse(a),parse(b)),(Some(x),Some(y)) if x<=y),
                    "Некорректный диапазон портов: {item}"
                );
            }
        }
        Ok(())
    }
    pub fn encoded(&self) -> String {
        format!(
            "mode={}\r\ntcp={}\r\nudp={}\r\n",
            self.mode, self.tcp, self.udp
        )
    }
}
pub fn names(dir: &Path) -> Vec<String> {
    let mut list = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if e.file_type().is_ok_and(|t| t.is_file())
                && lower.ends_with(".bat")
                && !lower.starts_with("service")
            {
                list.push(name);
            }
        }
    }
    list.sort_by_key(|s| (!s.eq_ignore_ascii_case("general.bat"), s.to_lowercase()));
    list
}
static JOIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\^[ \t]*\r?\n(?:[ \t]*\r?\n)*[ \t]*").unwrap());
static START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)^\s*@?start\s+(?:"[^"]*"\s+)?(?:/(?:min|max|b)\s+)*(?:"(?:%BIN%|%~dp0bin\\)(winws2?\.exe)"|(?:%BIN%)?(winws2?\.exe))\s+(--.*)$"#).unwrap()
});
static VAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%([^%]+)%").unwrap());
fn youtube(dir: &Path) -> (String, String) {
    let mode = fs::read_to_string(dir.join("utils/youtube_ws.enabled"))
        .map(|s| {
            s.lines()
                .find_map(|l| l.trim().strip_prefix("mode="))
                .unwrap_or("")
                .to_string()
        })
        .unwrap_or("ws-disorder".into());
    let (action,extra)=match mode.as_str(){
        "ws-fake"=>("--lua-desync=fake:blob=gz:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=5 --lua-desync=multidisorder:pos=1,midsld:ip_id=zero"," --blob=gz:0x00000000"),
        "ws-disorder"=>("--lua-desync=multidisorder:pos=1,midsld-1:ip_id=zero",""),
        "ws-disorder2"=>("--lua-desync=multidisorder:pos=1,sld+2,midsld+2,endhost-3:ip_id=zero",""),
        _=>return (String::new(),String::new())
    };
    (format!("--wf-tcp-empty=1 --ipcache-hostname=1 --lua-init=@\"{}\" --lua-init=@\"{}\"{extra}",dir.join("lua/wssize-compensate.lua").display(),dir.join("lua/wssize-retry.lua").display()),
    format!("--name=GooglevideoWS --filter-tcp=443 --hostlist-domains=googlevideo.com --payload=all --in-range=-s1 --lua-desync=wssize_first_retry --lua-desync=wssize_compensate --in-range=x --lua-desync=wssize:wsize=1:scale=1 --payload=tls_client_hello {action} --new"))
}
pub fn arguments(dir: &Path, name: &str) -> Result<String> {
    ensure!(
        names(dir).iter().any(|n| n == name),
        "Неизвестная стратегия: {name}"
    );
    let script = String::from_utf8_lossy(&fs::read(dir.join(name))?).into_owned();
    let joined = JOIN.replace_all(&script, " ");
    let mut commands = joined
        .lines()
        .filter_map(|s| START.captures(s.trim_start_matches('\u{feff}')));
    let command = commands
        .next()
        .context("В BAT не найдена команда запуска winws")?;
    ensure!(
        commands.next().is_none(),
        "В стратегии несколько команд запуска"
    );
    let exe = command.get(1).or_else(|| command.get(2)).unwrap().as_str();
    ensure!(
        engine(dir)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .eq_ignore_ascii_case(exe),
        "Стратегия предназначена для другого ядра"
    );
    let ports = Ports::read(dir)?;
    let tcp = if ["tcp", "all"].contains(&ports.mode.as_str()) {
        &ports.tcp
    } else {
        "12"
    };
    let udp = if ["udp", "all"].contains(&ports.mode.as_str()) {
        &ports.udp
    } else {
        "12"
    };
    let (options, profile) = if exe.eq_ignore_ascii_case("winws2.exe") {
        youtube(dir)
    } else {
        Default::default()
    };
    let mut template = String::new();
    let mut chars = command[3].chars();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if c == '"' {
            quoted = !quoted;
        }
        if !quoted && c == '^' {
            template.push(chars.next().context("Лишний символ ^")?)
        } else {
            template.push(c)
        }
    }
    ensure!(!quoted, "Не закрыты кавычки стратегии");
    let mut result = String::new();
    let mut pos = 0;
    for m in VAR.captures_iter(&template) {
        let span = m.get(0).unwrap();
        result.push_str(&template[pos..span.start()]);
        match m[1].to_ascii_lowercase().as_str() {
            "bin" | "lists" | "lua" => {
                result.push_str(&dir.join(m[1].to_ascii_lowercase()).to_string_lossy());
                result.push('\\');
            }
            "gamefiltertcp" => result.push_str(tcp),
            "gamefilterudp" => result.push_str(udp),
            "gamefilter" => result.push_str(if ports.mode == "udp" { udp } else { tcp }),
            "youtubewsoptions" => result.push_str(&options),
            "youtubewsprofile" => result.push_str(&profile),
            _ => bail!("Неизвестная переменная: {}", span.as_str()),
        }
        pos = span.end();
    }
    result.push_str(&template[pos..]);
    ensure!(
        result.encode_utf16().count() < 30000,
        "Слишком длинная команда"
    );
    Ok(result)
}
