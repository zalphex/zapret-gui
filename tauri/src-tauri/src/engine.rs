use crate::storage::{Component, Layout, Settings};
use crate::{config, host, package, probe, proxy_tray, storage, strategy};
use anyhow::{anyhow, ensure, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard,
};
use std::thread;
use std::time::{Duration, Instant};
type Workers = BTreeMap<Component, Arc<host::Worker>>;
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
#[derive(Clone, Serialize, serde::Deserialize)]
pub struct Line {
    pub at: u64,
    pub kind: String,
    pub message: String,
}

pub struct Engine {
    pub l: Layout,
    pub settings: Mutex<Settings>,
    workers: Mutex<Workers>,
    gate: Mutex<()>,
    closing: AtomicBool,
    active: Mutex<String>,
    log: Mutex<VecDeque<Line>>,
    pub cancel: AtomicBool,
    pub readings: Mutex<BTreeMap<usize, probe::Reading>>,
    pub probing: AtomicBool,
    pub notices: Mutex<BTreeMap<String, String>>,
}
impl Engine {
    pub fn new(l: Layout) -> Result<Self> {
        package::recover(&l)?;
        let mut settings = Settings::load(&l)?;
        if let Ok(enabled) = host::login_enabled() {
            settings.login = enabled;
        }
        storage::json(&l.settings(), &settings)?;
        let history = fs::read_to_string(l.log_file()).unwrap_or_default();
        let log = history
            .lines()
            .rev()
            .take(100)
            .filter_map(|s| serde_json::from_str(s).ok())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        Ok(Self {
            l,
            settings: Mutex::new(settings),
            workers: Default::default(),
            gate: Default::default(),
            closing: AtomicBool::new(false),
            active: Default::default(),
            log: Mutex::new(log),
            cancel: AtomicBool::new(false),
            readings: Default::default(),
            probing: AtomicBool::new(false),
            notices: Default::default(),
        })
    }
    pub fn report(&self, kind: &str, msg: impl Into<String>) {
        let row = Line {
            at: storage::now(),
            kind: kind.into(),
            message: msg.into(),
        };
        let mut log = lock(&self.log);
        log.push_back(row.clone());
        while log.len() > 100 {
            log.pop_front();
        }
        let path = self.l.log_file();
        if path.metadata().is_ok_and(|m| m.len() > 768 * 1024) {
            let _ = fs::rename(&path, path.with_extension("old.log"));
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            if let Ok(s) = serde_json::to_string(&row) {
                let _ = writeln!(f, "{s}");
            }
        }
    }
    pub fn operation<T>(&self, title: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let _guard = self
            .gate
            .try_lock()
            .map_err(|_| anyhow!("Дождись завершения текущей операции"))?;
        ensure!(
            !self.closing.load(Ordering::Acquire),
            "Панель завершает работу"
        );
        self.cancel.store(false, Ordering::Release);
        *lock(&self.active) = title.into();
        let result = f();
        lock(&self.active).clear();
        match &result {
            Ok(_) => self.report("ok", title),
            Err(e) => self.report("error", format!("{title} · {e:#}")),
        }
        result
    }
    pub fn busy(&self) -> bool {
        !lock(&self.active).is_empty()
    }
    pub fn checked(&self) -> Result<()> {
        ensure!(!self.cancel.load(Ordering::Acquire), "Проверка отменена");
        Ok(())
    }
    pub fn managed(&self, c: Component) -> bool {
        let mut workers = lock(&self.workers);
        if workers.get(&c).is_some_and(|p| p.alive()) {
            return true;
        }
        workers.remove(&c);
        false
    }
    pub fn origin(&self, c: Component) -> &'static str {
        if self.managed(c) {
            let workers = lock(&self.workers);
            return match (workers.get(&c), host::processes(c)) {
                (Some(own), Ok(ids)) if ids.iter().all(|pid| own.owns(*pid)) => "managed",
                _ => "unknown",
            };
        }
        match host::processes(c) {
            Ok(p) if p.is_empty() => "stopped",
            Ok(_) => "external",
            Err(_) => "unknown",
        }
    }
    fn guard(&self, c: Component) -> Result<()> {
        ensure!(matches!(self.origin(c),"stopped"|"managed"),"{} запущен вне этой панели. Его можно оставить работающим и продолжить проверку связи.",c.title());
        Ok(())
    }
    fn editable(&self, c: Component) -> Result<()> {
        let dir = self.l.component(c);
        storage::reject_link(&self.l.data)?;
        storage::reject_link(&self.l.components())?;
        storage::protected_tree(&dir)?;
        let location = fs::canonicalize(&dir)?;
        let workers = lock(&self.workers);
        for pid in host::processes(c)? {
            if workers.get(&c).is_some_and(|p| p.owns(pid)) {
                continue;
            }
            let image =
                host::process_image(pid).context("Не удалось определить путь внешнего процесса")?;
            let path = fs::canonicalize(image)?;
            ensure!(
                !path
                    .ancestors()
                    .any(|a| a.as_os_str().eq_ignore_ascii_case(location.as_os_str())),
                "Файлы этой установки используются внешним процессом"
            );
        }
        Ok(())
    }
    pub fn settings_change(&self, f: impl FnOnce(&mut Settings)) -> Result<()> {
        // The operation gate serializes writers. Readers needn't wait for disk I/O.
        let mut next = lock(&self.settings).clone();
        f(&mut next);
        storage::json(&self.l.settings(), &next)?;
        *lock(&self.settings) = next;
        Ok(())
    }
    pub fn selection(&self, c: Component) -> String {
        lock(&self.settings).selection(c).to_owned()
    }
    pub fn snapshot(&self) -> Result<Value> {
        let mut components = vec![];
        let legacy = package::legacy();
        for c in Component::ALL {
            let dir = self.l.component(c);
            let options = if c == Component::Zapret {
                strategy::names(&dir)
            } else {
                config::PROFILES.iter().map(|s| (*s).into()).collect()
            };
            components.push(json!({"id":c,"name":c.title(),"installed":storage::binary(&dir,c).is_file(),
                "version":storage::version(&dir),"origin":self.origin(c),"selected":self.selection(c),"options":options,
                "legacy":legacy.as_ref().is_some_and(|root|storage::binary(&root.join(c.folder()),c).is_file())}));
        }
        let zap = self.l.component(Component::Zapret);
        Ok(
            json!({"version":env!("CARGO_PKG_VERSION"),"root":self.l.root,"data":self.l.data,"admin":host::admin(),
            "components":components,"settings":lock(&self.settings).clone(),"active":lock(&self.active).clone(),
            "ports":strategy::Ports::read(&zap).ok(),"ipMode":config::mode(&config::lists(&self.l).join(config::LISTS[2])).unwrap_or("any"),
            "samples":config::samples(&zap),"lists":config::LISTS,"journal":lock(&self.log).clone(),
            "readings":lock(&self.readings).values().cloned().collect::<Vec<_>>(),"probing":self.probing.load(Ordering::Acquire),
            "updates":lock(&self.notices).clone()}),
        )
    }
    pub fn measure(&self) -> Result<Vec<probe::Reading>> {
        if self.probing.swap(true, Ordering::AcqRel) {
            return Ok(lock(&self.readings).values().cloned().collect());
        }
        let result = (|| -> Result<_> {
            let client = probe::client()?;
            let endpoint = if self.managed(Component::Telegram) {
                probe::proxy_endpoint(&self.l).ok()
            } else {
                probe::external_endpoint()
            };
            thread::scope(|s| {
                for i in 0..probe::SERVICES.len() {
                    let client = &client;
                    let ep = endpoint.clone();
                    s.spawn(move || {
                        let reading = probe::measure(client, i, ep);
                        lock(&self.readings).insert(i, reading);
                    });
                }
            });
            Ok(lock(&self.readings).values().cloned().collect())
        })();
        self.probing.store(false, Ordering::Release);
        result
    }
    pub fn start(&self, c: Component, name: &str) -> Result<()> {
        package::require_installed(&self.l, c)?;
        self.guard(c)?;
        if self.managed(c) {
            return Ok(());
        }
        let dir = self.l.component(c);
        let exe = storage::binary(&dir, c);
        let (args, cwd, port) = match c {
            Component::Zapret => {
                ensure!(host::admin(),"Для запуска драйвера открой «Настройки» → «Запустить с правами администратора»");
                config::init_lists(&dir)?;
                (strategy::arguments(&dir, name)?, dir.join("bin"), None)
            }
            Component::Telegram => {
                config::proxy_profile(&self.l, name)?;
                let (port, _) = probe::proxy_endpoint(&self.l)?;
                ensure!(
                    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok(),
                    "Локальный порт {port} занят"
                );
                ("--portable".into(), dir.clone(), Some(port))
            }
        };
        let worker = Arc::new(host::Worker::spawn(&exe, &args, &cwd)?);
        if let Some(port) = port {
            let start = Instant::now();
            while worker.alive()
                && !host::listener_ours(port, &worker)
                && start.elapsed() < Duration::from_secs(18)
            {
                thread::sleep(Duration::from_millis(180));
            }
            ensure!(
                worker.alive() && host::listener_ours(port, &worker),
                "Прокси не открыл локальный порт {port}"
            );
            proxy_tray::watch(&worker);
        } else {
            thread::sleep(Duration::from_millis(550));
            ensure!(
                worker.alive(),
                "winws завершился при запуске. Проверь стратегию и драйвер WinDivert"
            );
        }
        lock(&self.workers).insert(c, worker);
        Ok(())
    }
    pub fn stop(&self, c: Component) -> Result<()> {
        let mut map = lock(&self.workers);
        if let Some(w) = map.get(&c) {
            w.stop()?;
        }
        map.remove(&c);
        Ok(())
    }
    pub fn quit(&self) -> Result<()> {
        let _guard = self
            .gate
            .try_lock()
            .map_err(|_| anyhow!("Сначала заверши или отмени текущую операцию"))?;
        for c in Component::ALL {
            self.stop(c)?;
        }
        self.closing.store(true, Ordering::Release);
        Ok(())
    }
    pub fn change_files(
        &self,
        c: Component,
        paths: &[PathBuf],
        change: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        package::require_installed(&self.l, c)?;
        self.editable(c)?;
        let running = self.managed(c);
        let selection = self.selection(c);
        let saved = paths
            .iter()
            .map(|p| config::limited(p))
            .collect::<Result<Vec<_>>>()?;
        if running {
            self.stop(c)?;
        }
        let result = change().and_then(|_| {
            if running {
                self.start(c, &selection)
            } else {
                Ok(())
            }
        });
        if let Err(e) = result {
            for (p, b) in paths.iter().zip(saved) {
                match b {
                    Some(bytes) => storage::atomic(p, &bytes)?,
                    None if p.exists() => fs::remove_file(p)?,
                    _ => {}
                }
            }
            if running {
                self.start(c, &selection)
                    .context("Не удалось вернуть предыдущий запуск")?;
            }
            return Err(e);
        }
        Ok(())
    }
    pub fn apply(&self, c: Component, name: &str) -> Result<()> {
        self.guard(c)?;
        let prev = self.selection(c);
        let was = self.managed(c);
        if c == Component::Zapret {
            strategy::arguments(&self.l.component(c), name)?;
        } else {
            ensure!(config::PROFILES.contains(&name), "Неизвестный профиль")
        }
        self.stop(c)?;
        if let Err(e) = self
            .start(c, name)
            .and_then(|_| self.settings_change(|s| s.select(c, name)))
        {
            self.stop(c)?;
            if c == Component::Telegram {
                config::proxy_profile(&self.l, &prev)?;
            }
            if was {
                self.start(c, &prev)?;
            }
            return Err(e);
        }
        Ok(())
    }
    pub fn install(&self, c: Component, import: bool) -> Result<()> {
        let live = self.l.component(c);
        let original = self.selection(c);
        let (stage, from_legacy) = if import {
            package::stage_legacy(&self.l, c)?
        } else {
            let client = package::client()?;
            let (ver, asset) = package::latest(&client, c)?;
            if storage::version(&live) == ver && storage::binary(&live, c).is_file() {
                return Ok(());
            }
            self.report("info", format!("Загрузка {} {ver}", c.title()));
            (package::prepare(&self.l, c, &ver, asset, &client)?, None)
        };
        let was = self.managed(c);
        let previous = self.l.components().join(format!("{}.previous", c.folder()));
        ensure!(
            !previous.exists(),
            "Сохранилась незавершённая установка. Перезапусти панель для восстановления"
        );
        if live.exists() {
            self.editable(c)?;
        }
        if was {
            self.stop(c)?;
        }
        let mut moved = false;
        let mut swapped = false;
        let result = (|| -> Result<()> {
            package::preserve(&live, &stage.ready, c)?;
            let mut selected = from_legacy.unwrap_or(original.clone());
            match c {
                Component::Zapret => {
                    if !strategy::names(&stage.ready).contains(&selected) {
                        selected = "general.bat".into();
                    }
                    strategy::arguments(&stage.ready, &selected)?;
                }
                Component::Telegram if !config::PROFILES.contains(&selected.as_str()) => {
                    selected = "Standard".into()
                }
                _ => {}
            }
            if live.exists() {
                fs::rename(&live, &previous)?;
                moved = true;
            }
            fs::rename(&stage.ready, &live)?;
            swapped = true;
            if c == Component::Telegram {
                config::ensure_proxy(&self.l)?;
            } else {
                config::init_lists(&live)?;
            }
            if was {
                self.start(c, &selected)?;
            }
            self.settings_change(|s| s.select(c, &selected))?;
            if moved {
                fs::rename(&previous, stage.dir.join("old"))?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            if swapped {
                self.stop(c)?;
                fs::rename(&live, stage.dir.join("failed"))?;
            }
            if moved && previous.exists() {
                fs::rename(&previous, &live)?;
            }
            self.settings_change(|s| s.select(c, &original))?;
            if was {
                self.start(c, &original)
                    .context("Не удалось перезапустить прежнюю версию")?;
            }
            return Err(e);
        }
        lock(&self.notices).remove(c.folder());
        Ok(())
    }
    pub fn remove(&self, c: Component) -> Result<()> {
        let live = self.l.component(c);
        package::require_installed(&self.l, c)?;
        self.editable(c)?;
        let was = self.managed(c);
        let original = self.selection(c);
        self.stop(c)?;
        let stage = package::Stage::new(&self.l)?;
        if let Err(e) = fs::rename(&live, &stage.ready) {
            if was {
                self.start(c, &original)?;
            }
            return Err(e.into());
        }
        if let Err(e) = self.settings_change(|s| s.select(c, Settings::default().selection(c))) {
            fs::rename(&stage.ready, &live)?;
            if was {
                self.start(c, &original)?;
            }
            return Err(e);
        }
        lock(&self.notices).remove(c.folder());
        Ok(())
    }
    pub fn startup(&self, login: bool) {
        let s = lock(&self.settings).clone();
        if login && !s.login {
            return;
        }
        for c in Component::ALL {
            if login
                && !(if c == Component::Zapret {
                    s.login_zapret
                } else {
                    s.login_telegram
                })
            {
                continue;
            }
            if !storage::binary(&self.l.component(c), c).is_file() || self.origin(c) != "stopped" {
                continue;
            }
            if let Err(e) = self.start(c, s.selection(c)) {
                self.report("info", format!("{} · {e:#}", c.title()))
            }
        }
    }
    pub fn test(&self, c: Component, apply: bool, background: bool) -> Result<String> {
        self.guard(c)?;
        package::require_installed(&self.l, c)?;
        if c == Component::Zapret {
            ensure!(
                host::admin(),
                "Для теста конфигов zapret нужны права администратора"
            );
        }
        let was = self.managed(c);
        let orig = self.selection(c);
        let dir = self.l.component(c);
        let mut names = if c == Component::Zapret {
            strategy::names(&dir)
        } else {
            config::PROFILES.map(str::to_owned).to_vec()
        };
        if background {
            names.retain(|n| n != &orig);
        }
        let client = probe::client()?;
        let proxy_path = self.l.probe_config();
        let cfg = if c == Component::Telegram {
            config::ensure_proxy(&self.l)?;
            Some(fs::read(&proxy_path)?)
        } else {
            None
        };
        let run = (|| -> Result<String> {
            let mut best: Option<(usize, usize, u64, String)> = None;
            for (i, name) in names.iter().enumerate() {
                self.checked()?;
                self.stop(c)?;
                self.guard(c)?;
                self.report(
                    "info",
                    format!("{} · {}/{} · {name}", c.title(), i + 1, names.len()),
                );
                if let Err(e) = self.start(c, name) {
                    self.report("info", e.to_string());
                    continue;
                }
                let mut times = vec![];
                let mut coverage = 0;
                let targets = if c == Component::Zapret && background {
                    3
                } else {
                    2
                };
                for index in 0..targets {
                    let mut hit = false;
                    for _ in 0..2 {
                        self.checked()?;
                        let res = if c == Component::Zapret {
                            probe::https(
                                &client,
                                [
                                    probe::SERVICES[0].1,
                                    probe::SERVICES[1].1,
                                    "https://store.steampowered.com/",
                                ][index],
                                probe::TRIAL_TIMEOUT,
                            )
                        } else {
                            let (port, key) = probe::proxy_endpoint(&self.l)?;
                            probe::mtproto(port, &key, [2, 4][index])
                        };
                        if let Ok(ms) = res {
                            times.push(ms);
                            hit = true;
                        }
                    }
                    if hit {
                        coverage += 1;
                    }
                }
                self.report(
                    "info",
                    format!("{name} · ответов {}/{}", times.len(), targets * 2),
                );
                if !times.is_empty() && (!background || times.len() == targets * 2) {
                    let avg = times.iter().sum::<u64>() / times.len() as u64;
                    if best.as_ref().is_none_or(|(a, b, t, _)| {
                        (coverage, times.len(), std::cmp::Reverse(avg))
                            > (*a, *b, std::cmp::Reverse(*t))
                    }) {
                        best = Some((coverage, times.len(), avg, name.clone()));
                    }
                }
            }
            self.checked()?;
            best.map(|x| x.3)
                .context("Ни один профиль не прошёл проверку")
        })();
        self.stop(c)?;
        if let Some(bytes) = cfg {
            storage::atomic(&proxy_path, &bytes)?;
        }
        if was {
            self.start(c, &orig)
                .context("Восстановление исходного запуска")?;
        }
        let winner = run?;
        if apply {
            self.apply(c, &winner)?;
        }
        self.report("ok", format!("Лучший профиль · {winner}"));
        Ok(winner)
    }
    pub fn background(&self) -> Result<()> {
        if !lock(&self.settings).autocheck || self.origin(Component::Zapret) != "managed" {
            return Ok(());
        }
        let client = probe::client()?;
        let healthy = || {
            thread::scope(|s| {
                [
                    probe::SERVICES[0].1,
                    probe::SERVICES[1].1,
                    "https://store.steampowered.com/",
                ]
                .map(|u| s.spawn(|| probe::https(&client, u, probe::TRIAL_TIMEOUT)))
                .into_iter()
                .all(|h| h.join().is_ok_and(|v| v.is_ok()))
            })
        };
        if healthy() {
            return Ok(());
        }
        thread::sleep(Duration::from_secs(3));
        self.checked()?;
        if !healthy() && self.origin(Component::Zapret) == "managed" {
            self.test(Component::Zapret, true, true)?;
        }
        Ok(())
    }
}
