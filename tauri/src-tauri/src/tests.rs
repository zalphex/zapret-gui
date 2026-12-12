use super::*;
use crate::storage::Component::*;
use std::io::Write;
use std::path::PathBuf;
mod proxy_tray_shell;
mod window;
#[test]
fn legacy_transfer_is_atomic_repeatable_and_keeps_user_data() {
    let f = Fixture::new();
    let old = f.0.root.join("2.x");
    let dest = Layout::at(f.0.root.join("Новая панель"));
    fs::create_dir_all(&dest.data).unwrap();
    let tg = old.join("TG");
    let zap = old.join("Zapret");
    let key = "1234567890abcdef1234567890abcdef";
    let proxy = tg.join("TgWsProxy_data/config.json");
    let list = zap.join("lists/list-general-user.txt");
    storage::atomic(&tg.join("TgWsProxy_windows.exe"), b"tg").unwrap();
    storage::atomic(&zap.join("bin/winws2.exe"), b"zap").unwrap();
    storage::atomic(&list, b"example.org\r\n").unwrap();
    storage::json(&old.join("state.json"), &serde_json::json!({"Zapret":"general (ALT).bat","TG":"Без CF","ZapretVersion":"2.0.0","TGVersion":"v1.12.0"})).unwrap();
    let prefs = storage::Settings {
        login_hidden: false,
        autocheck: true,
        ..Default::default()
    };
    storage::atomic(&proxy, b"broken").unwrap();
    assert!(migration::copy_data(&dest, &old, prefs.clone()).is_err());
    assert!(fs::read_dir(&dest.data).unwrap().next().is_none());
    storage::json(
        &proxy,
        &serde_json::json!({"host":"127.0.0.1","port":19876,"secret":key,"other":"keep"}),
    )
    .unwrap();
    migration::copy_data(&dest, &old, prefs.clone()).unwrap();
    assert_eq!(
        fs::read(dest.probe_config()).unwrap(),
        fs::read(&proxy).unwrap()
    );
    assert_eq!(
        fs::read(dest.component(Zapret).join("lists/list-general-user.txt")).unwrap(),
        fs::read(&list).unwrap()
    );
    let mut saved = storage::Settings::load(&dest).unwrap();
    assert_eq!(
        (
            saved.strategy.as_str(),
            saved.profile.as_str(),
            saved.login_hidden,
            saved.autocheck
        ),
        ("general (ALT).bat", "Без CF", false, true)
    );
    assert_eq!(storage::version(&dest.component(Telegram)), "v1.12.0");
    saved.profile = "Standard".into();
    storage::json(&dest.settings(), &saved).unwrap();
    migration::copy_data(&dest, &old, prefs).unwrap();
    assert_eq!(storage::Settings::load(&dest).unwrap().profile, "Standard");
}
struct Fixture(Layout);
impl Fixture {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("Проверка папки {:016x}", rand::random::<u64>()));
        let l = Layout::at(root);
        l.init().unwrap();
        Self(l)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0.root);
    }
}
#[test]
fn selected_location_is_used_for_every_private_path() {
    let f = Fixture::new();
    let l = &f.0;
    for p in [
        l.data.clone(),
        l.temp(),
        l.webview(),
        l.log_file(),
        l.settings(),
        l.probe_config(),
        l.component(Zapret),
        l.component(Telegram),
    ] {
        assert!(p.starts_with(&l.root));
    }
    storage::json(&l.settings(), &storage::Settings::default()).unwrap();
    assert!(l.settings().is_file());
}
#[test]
fn port_ranges_reject_invalid_bounds() {
    for tcp in ["0", "65536", "120-12", "1,,2"] {
        assert!(strategy::Ports {
            tcp: tcp.into(),
            ..Default::default()
        }
        .validate()
        .is_err());
    }
}
#[test]
fn strategies_support_both_engines_and_spaces() {
    let f = Fixture::new();
    let dir = f.0.component(Zapret);
    fs::create_dir_all(dir.join("bin")).unwrap();
    for exe in ["winws.exe", "winws2.exe"] {
        fs::write(dir.join("bin").join(exe), []).unwrap();
        let cmd=format!("start \"zapret\" /min \"%BIN%{exe}\" --wf-tcp=%GameFilterTCP% ^\r\n\r\n --hostlist=\"%LISTS%user.txt\" %YoutubeWSProfile%");
        fs::write(dir.join("general.bat"), &cmd).unwrap();
        let line = strategy::arguments(&dir, "general.bat").unwrap();
        assert!(
            line.contains("--wf-tcp=12") && line.contains("Проверка папки") && !line.contains('%')
        );
        assert_eq!(line.contains("GooglevideoWS"), exe == "winws2.exe");
        fs::write(dir.join("general.bat"), format!("{cmd}\n{cmd}")).unwrap();
        assert!(strategy::arguments(&dir, "general.bat").is_err());
    }
}
#[test]
fn telegram_settings_stay_portable() {
    let f = Fixture::new();
    config::ensure_proxy(&f.0).unwrap();
    let before = probe::proxy_endpoint(&f.0).unwrap();
    config::proxy_profile(&f.0, "Без CF").unwrap();
    assert_eq!(before, probe::proxy_endpoint(&f.0).unwrap());
    assert_eq!(before.1.len(), 32);
    assert!(config::set_proxy_fields(&f.0, 0, "invalid").is_err());
}
#[test]
fn inactive_ipset_preserves_user_list() {
    let f = Fixture::new();
    let l = &f.0;
    let dir = config::lists(l);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(config::LISTS[2]);
    fs::write(&path, "192.0.2.0/24\r\n").unwrap();
    config::filters(l, &Default::default(), "none").unwrap();
    let edit = config::list(l, config::LISTS[2]).unwrap();
    assert!(edit.inactive);
    assert!(edit.text.contains("192.0.2"));
    config::filters(l, &Default::default(), "loaded").unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), edit.text);
    assert!(config::encode(config::LISTS[2], "10.0.0.1/77").is_err());
}
#[test]
fn archive_rejects_escaping_paths() {
    let f = Fixture::new();
    for (i, name) in [
        "../escape",
        "C:/escape",
        "CON.txt",
        "../outside/a.txt",
        "file:stream",
    ]
    .iter()
    .enumerate()
    {
        let p = f.0.temp().join("input.zip");
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        z.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"fixture").unwrap();
        z.finish().unwrap();
        assert!(package::extract(&p, &f.0.temp().join(format!("out{i}"))).is_err());
    }
}
#[test]
fn interrupted_upgrade_recovers_previous() {
    let f = Fixture::new();
    let old = f.0.components().join("TG.previous");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join(".version"), "old").unwrap();
    let live = f.0.component(Telegram);
    fs::create_dir_all(&live).unwrap();
    fs::write(live.join(".version"), "new").unwrap();
    package::recover(&f.0).unwrap();
    assert_eq!(storage::version(&live), "old");
}
#[test]
fn status_timeout_matches_tested_release() {
    assert_eq!(probe::STATUS_TIMEOUT, Duration::from_secs(10));
    assert!(probe::TRIAL_TIMEOUT < probe::STATUS_TIMEOUT);
}
#[test]
fn install_root_is_independent_of_working_directory() {
    let l = Layout::at(PathBuf::from(r"E:\Мои утилиты\zapretGUI"));
    assert_eq!(
        l.settings(),
        PathBuf::from(r"E:\Мои утилиты\zapretGUI\zapretGUI-data\settings.json")
    );
}

#[test]
fn private_job_stops_only_its_worker() {
    let dir = host::sysdir();
    let worker = host::Worker::spawn(&dir.join("ping.exe"), "-n 30 127.0.0.1", &dir).unwrap();
    assert!(worker.alive() && worker.owns(worker.pid));
    assert!(!worker.owns(std::process::id()));
    worker.stop().unwrap();
    assert!(!worker.alive());
}

#[test]
fn loopback_probe_verifies_listener_owner() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(host::listener_matches(port, |pid| pid == std::process::id()));
    assert!(!host::listener_matches(port, |_| false));
}

#[test]
#[ignore = "Requires an unpacked Flowseal release in ZAPRETGUI_FIXTURES"]
fn upstream_strategies() {
    let dir = PathBuf::from(std::env::var_os("ZAPRETGUI_FIXTURES").unwrap());
    let names = strategy::names(&dir);
    assert!(!names.is_empty());
    for name in &names {
        let args = strategy::arguments(&dir, name).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        assert!(args.contains("--wf-"), "{name}");
    }
    println!("Flowseal strategies parsed: {}", names.len());
}
