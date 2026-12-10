use crate::{
    host, package,
    storage::{self, Component, Layout},
};
use anyhow::{bail, ensure, Context, Result};
use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;

pub fn diagnose(l: &Layout) -> Result<Vec<String>> {
    use winreg::{enums::*, RegKey};
    let mut lines = vec![
        format!("Каталог установки · {}", l.root.display()),
        format!(
            "Права администратора · {}",
            if host::admin() { "есть" } else { "нет" }
        ),
    ];
    for c in Component::ALL {
        let ids = host::processes(c)?;
        lines.push(format!(
            "{} · процессов {} · локальная версия {}",
            c.title(),
            ids.len(),
            {
                let v = storage::version(&l.component(c));
                if v.is_empty() {
                    "—".into()
                } else {
                    v
                }
            }
        ));
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for name in ["zapret", "WinDivert", "BFE", "Dnscache", "GoodbyeDPI"] {
        let installed = hklm
            .open_subkey(format!(r"SYSTEM\CurrentControlSet\Services\{name}"))
            .is_ok();
        lines.push(format!(
            "Служба {name} · {}",
            if installed {
                "зарегистрирована"
            } else {
                "отсутствует"
            }
        ));
    }
    let proxy = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
        .and_then(|k| k.get_value::<u32, _>("ProxyEnable"))
        .unwrap_or(0);
    lines.push(format!(
        "Системный прокси · {}",
        if proxy == 0 {
            "выключен"
        } else {
            "включён"
        }
    ));
    Ok(lines)
}
pub fn hosts(l: &Layout) -> Result<()> {
    ensure!(
        host::admin(),
        "Для изменения hosts нужны права администратора"
    );
    let file = host::sysdir().join("drivers/etc/hosts");
    storage::reject_link(&file)?;
    let old = fs::read(&file)?;
    let text = std::str::from_utf8(&old).context("Неподдерживаемая кодировка hosts")?;
    let src = package::text(
        &package::client()?,
        "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/main/.service/hosts",
        256 * 1024,
    )?;
    let mut rows = vec![];
    for l in src
        .lines()
        .map(str::trim)
        .filter(|s| !s.starts_with('#') && !s.is_empty())
    {
        let fields = l.split_whitespace().collect::<Vec<_>>();
        ensure!(
            fields.len() == 2
                && fields[0].parse::<std::net::IpAddr>().is_ok()
                && fields[1]
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)),
            "Некорректная запись в списке hosts"
        );
        rows.push(l)
    }
    ensure!(!rows.is_empty(), "Пустой список hosts");
    const BEGIN: &str = "# zapretgui: Flowseal hosts begin";
    const END: &str = "# zapretgui: Flowseal hosts end";
    let mut lines = text.lines().collect::<Vec<_>>();
    let a: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| **l == BEGIN)
        .map(|(i, _)| i)
        .collect();
    let b: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| **l == END)
        .map(|(i, _)| i)
        .collect();
    match (a.as_slice(), b.as_slice()) {
        ([], []) => {}
        ([a], [b]) if a < b => {
            lines.drain(*a..=*b);
        }
        _ => bail!("Проверь границы блока Flowseal в hosts"),
    }
    while lines.last() == Some(&"") {
        lines.pop();
    }
    lines.extend(["", BEGIN]);
    lines.extend(rows);
    lines.extend([END, ""]);
    let next = lines.join("\r\n");
    if next.as_bytes() == old {
        return Ok(());
    }
    storage::atomic(
        &l.data.join("backups").join(format!(
            "hosts-{}-{:x}.bak",
            storage::now(),
            rand::random::<u32>()
        )),
        &old,
    )?;
    ensure!(fs::read(&file)? == old, "hosts изменён другим приложением");
    storage::atomic(&file, next.as_bytes())
}
pub fn timestamps() -> Result<()> {
    ensure!(host::admin(), "Нужны права администратора");
    let r = Command::new(host::sysdir().join("netsh.exe"))
        .args(["interface", "tcp", "set", "global", "timestamps=enabled"])
        .creation_flags(0x08000000)
        .output()?;
    ensure!(
        r.status.success(),
        "Windows отклонила изменение TCP timestamps"
    );
    Ok(())
}
