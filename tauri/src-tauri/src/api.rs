use crate::{
    config,
    engine::{lock, Engine},
    host, maintenance, package, probe,
    storage::{self, Component},
    strategy, updates,
};
use anyhow::{bail, ensure, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::sync::Arc;
use tauri::{AppHandle, Manager};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Install {
        component: Component,
    },
    Import {
        component: Component,
    },
    Remove {
        component: Component,
    },
    Start {
        component: Component,
    },
    Stop {
        component: Component,
    },
    Apply {
        component: Component,
        name: String,
    },
    Test {
        component: Component,
        apply: bool,
    },
    ReadList {
        name: String,
    },
    SaveList {
        name: String,
        text: String,
        token: String,
    },
    Filters {
        ports: strategy::Ports,
        mode: String,
    },
    UpdateIps,
    Sample {
        name: String,
        game: bool,
    },
    Setting {
        key: String,
        enabled: bool,
    },
    ReadProxy,
    SaveProxy {
        port: u16,
        secret: String,
    },
    TelegramLink,
    OpenTelegram,
    Folder {
        which: String,
    },
    Diagnose,
    Hosts,
    Timestamps,
    CheckVersions,
    PanelUpdate,
    InstallPanel {
        version: String,
    },
    Elevate,
    Quit,
}
impl Action {
    fn title(&self) -> String {
        match self {
            Self::Install { component } => {
                return format!("Установка / обновление {}", component.title())
            }
            Self::Import { component } => return format!("Импорт {} из 2.x", component.title()),
            Self::Remove { component } => return format!("Удаление {}", component.title()),
            Self::Start { component } => return format!("Запуск {}", component.title()),
            Self::Stop { component } => return format!("Остановка {}", component.title()),
            Self::Apply { name, .. } => return format!("Применение · {name}"),
            Self::Test { .. } => "Проверка профилей",
            Self::SaveList { .. } => "Сохранение списка",
            Self::Filters { .. } => "Применение фильтров",
            Self::UpdateIps => "Обновление IPSet",
            Self::Sample { .. } => "Замена шаблона UDP",
            Self::Setting { .. } => "Сохранение настроек",
            Self::SaveProxy { .. } => "Сохранение конфигурации прокси",
            Self::Diagnose => "Диагностика",
            Self::Hosts => "Обновление hosts",
            Self::Timestamps => "Включение TCP timestamps",
            Self::CheckVersions => "Проверка версий компонентов",
            Self::PanelUpdate => "Проверка версии панели",
            Self::InstallPanel { .. } => "Обновление панели",
            _ => "Операция панели",
        }
        .into()
    }
}
fn link(e: &Engine) -> Result<String> {
    let (p, k) = probe::proxy_endpoint(&e.l)?;
    Ok(format!("tg://proxy?server=127.0.0.1&port={p}&secret=dd{k}"))
}
pub fn run(e: &Engine, app: &AppHandle, action: Action) -> Result<Value> {
    use Action::*;
    // These operations neither change components nor need the component mutation lock.
    match &action {
        ReadList { name } => return Ok(json!(config::list(&e.l, name)?)),
        ReadProxy => {
            let (port, secret) = probe::proxy_endpoint(&e.l)?;
            return Ok(json!({"port":port,"secret":secret}));
        }
        TelegramLink => return Ok(json!(link(e)?)),
        OpenTelegram => {
            host::shell("open", link(e)?.as_ref(), None)?;
            return Ok(Value::Null);
        }
        Folder { which } => {
            let path = match which.as_str() {
                "root" => e.l.root.clone(),
                "logs" => e.l.logs(),
                "lists" => config::lists(&e.l),
                "zapret" => e.l.component(Component::Zapret),
                "telegram" => e.l.component(Component::Telegram),
                _ => bail!("Неизвестная папка"),
            };
            ensure!(path.is_dir(), "Папка пока отсутствует");
            host::shell("open", path.as_os_str(), None)?;
            return Ok(Value::Null);
        }
        Quit => {
            e.quit()?;
            app.exit(0);
            return Ok(Value::Null);
        }
        Elevate => {
            ensure!(!e.busy(), "Дождись завершения операции");
            host::elevate(false)?;
            e.quit()?;
            app.exit(0);
            return Ok(Value::Null);
        }
        _ => {}
    }
    let title = action.title();
    e.operation(&title, || run_exclusive(e, app, action))
}
fn run_exclusive(e: &Engine, app: &AppHandle, action: Action) -> Result<Value> {
    use Action::*;
    match action {
        Install { component } => e.install(component, false)?,
        Import { component } => e.install(component, true)?,
        Remove { component } => e.remove(component)?,
        Start { component } => e.start(component, &e.selection(component))?,
        Stop { component } => {
            ensure!(e.managed(component), "Панель не запускала этот процесс");
            e.stop(component)?;
        }
        Apply { component, name } => e.apply(component, &name)?,
        Test { component, apply } => return Ok(json!(e.test(component, apply, false)?)),
        Filters { ports, mode } => {
            let paths = config::filter_files(&e.l);
            e.change_files(Component::Zapret, &paths, || {
                config::filters(&e.l, &ports, &mode)
            })?;
        }
        SaveList { name, text, token } => {
            let edit = config::list(&e.l, &name)?;
            ensure!(edit.token == token, "Файл изменился. Открой его заново");
            let data = config::encode(&name, &text)?;
            let write = || {
                ensure!(
                    config::list(&e.l, &name)?.token == token,
                    "Файл изменился во время редактирования"
                );
                storage::atomic(&edit.path, &data)
            };
            if edit.inactive {
                write()?;
            } else {
                e.change_files(Component::Zapret, std::slice::from_ref(&edit.path), write)?;
            }
        }
        UpdateIps => {
            let edit = config::list(&e.l, config::LISTS[2])?;
            let s=package::text(&package::client()?,"https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/main/.service/ipset-service.txt",config::LIMIT)?;
            let bytes = config::encode(config::LISTS[2], &s)?;
            ensure!(
                config::list(&e.l, &edit.name)?.token == edit.token,
                "IPSet изменился во время загрузки"
            );
            if let Some(prev) = config::limited(&edit.path)? {
                if prev == bytes {
                    return Ok(Value::Null);
                }
                storage::atomic(
                    &edit.path.with_file_name(format!(
                        "ipset-all.txt.before-update.{}-{:x}.bak",
                        storage::now(),
                        rand::random::<u32>()
                    )),
                    &prev,
                )?;
            }
            e.change_files(Component::Zapret, std::slice::from_ref(&edit.path), || {
                storage::atomic(&edit.path, &bytes)
            })?;
        }
        Sample { name, game } => {
            let dir = e.l.component(Component::Zapret);
            ensure!(
                config::samples(&dir).contains(&name),
                "Выбери шаблон пакета"
            );
            let dest = dir.join("bin").join(if game {
                "ACTIVE_GAME_UDP.bin"
            } else {
                "ACTIVE_DISCORD_UDP.bin"
            });
            let data = fs::read(dir.join("bin").join(name))?;
            e.change_files(Component::Zapret, std::slice::from_ref(&dest), || {
                storage::atomic(&dest, &data)
            })?;
        }
        Setting { key, enabled } => {
            ensure!(
                [
                    "login",
                    "login_hidden",
                    "login_zapret",
                    "login_telegram",
                    "tray",
                    "autocheck"
                ]
                .contains(&key.as_str()),
                "Неизвестная настройка"
            );
            let prior = lock(&e.settings).login;
            if key == "login" {
                host::set_login(enabled)?;
            }
            let result = e.settings_change(|s| match key.as_str() {
                "login" => s.login = enabled,
                "login_hidden" => s.login_hidden = enabled,
                "login_zapret" => s.login_zapret = enabled,
                "login_telegram" => s.login_telegram = enabled,
                "tray" => s.tray = enabled,
                "autocheck" => s.autocheck = enabled,
                _ => {}
            });
            if result.is_err() && key == "login" {
                host::set_login(prior)?;
            }
            result?;
        }
        SaveProxy { port, secret } => {
            let p = e.l.probe_config();
            e.change_files(Component::Telegram, &[p], || {
                config::set_proxy_fields(&e.l, port, &secret)
            })?;
        }
        Diagnose => {
            let rows = maintenance::diagnose(&e.l)?;
            for row in &rows {
                e.report("info", row);
            }
            return Ok(json!(rows));
        }
        Hosts => maintenance::hosts(&e.l)?,
        Timestamps => maintenance::timestamps()?,
        CheckVersions => {
            let rows = check_components(e)?;
            return Ok(json!(rows));
        }
        PanelUpdate => return Ok(json!(updates::available()?)),
        InstallPanel { version } => {
            let exe = updates::download(&e.l, &version)?;
            host::shell(
                "open",
                exe.as_os_str(),
                Some(&format!("/FROMPANEL /D={}", e.l.root.display())),
            )?;
            app.exit(0);
        }
        _ => bail!("Неизвестная операция"),
    }
    Ok(Value::Null)
}
pub fn check_components(e: &Engine) -> Result<Vec<String>> {
    let client = package::client()?;
    let mut rows = vec![];
    for c in Component::ALL {
        let (tag, _) = package::latest(&client, c)?;
        let current = storage::version(&e.l.component(c));
        if !current.is_empty() && current != tag {
            lock(&e.notices).insert(c.folder().into(), tag.clone());
        } else {
            lock(&e.notices).remove(c.folder());
        }
        rows.push(format!("{} · {tag}", c.title()));
    }
    Ok(rows)
}
pub fn state(app: &AppHandle) -> Arc<Engine> {
    app.state::<Arc<Engine>>().inner().clone()
}
