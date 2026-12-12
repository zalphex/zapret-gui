use crate::storage::Layout;
use aes::cipher::{KeyIvInit, StreamCipher};
use anyhow::{bail, ensure, Context, Result};
use rand::{rngs::OsRng, RngCore};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::ptr::null;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::NetworkManagement::IpHelper::*;

pub const SERVICES: [(&str, &str, &str); 3] = [
    ("YouTube", "https://www.youtube.com/", "www.youtube.com"),
    (
        "Discord",
        "https://discord.com/api/v10/gateway",
        "discord.com",
    ),
    ("Telegram", "https://web.telegram.org/", "telegram.org"),
];
pub const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
pub const TRIAL_TIMEOUT: Duration = Duration::from_millis(3500);
pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .user_agent(concat!("zapretGUI/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}
pub fn https(client: &Client, url: &str, timeout: Duration) -> Result<u64> {
    let started = Instant::now();
    let r = client.get(url).timeout(timeout).send().map_err(|e| {
        if e.is_timeout() {
            anyhow::anyhow!("тайм-аут")
        } else {
            anyhow::anyhow!("ошибка подключения")
        }
    })?;
    ensure!(
        r.status().is_success() || r.status().is_redirection(),
        "HTTP {}",
        r.status().as_u16()
    );
    Ok(started.elapsed().as_millis() as u64)
}
fn icmp(host: &str) -> Result<u64> {
    let ip = (host, 0)
        .to_socket_addrs()?
        .find_map(|s| {
            if let SocketAddr::V4(v) = s {
                Some(*v.ip())
            } else {
                None
            }
        })
        .context("нет IPv4")?;
    let payload = b"zapretGUI";
    let mut buf = [0u64; 32];
    unsafe {
        let h = IcmpCreateFile();
        if h == INVALID_HANDLE_VALUE {
            bail!("ICMP недоступен")
        }
        let n = IcmpSendEcho(
            h,
            u32::from_ne_bytes(ip.octets()),
            payload.as_ptr().cast(),
            payload.len() as u16,
            null(),
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(&buf) as u32,
            1450,
        );
        IcmpCloseHandle(h);
        ensure!(n > 0, "нет ответа");
        let reply = &*buf.as_ptr().cast::<ICMP_ECHO_REPLY>();
        ensure!(reply.Status == 0, "нет ответа");
        Ok(reply.RoundTripTime as u64)
    }
}
#[derive(Clone, Serialize)]
pub struct Reading {
    pub service: String,
    pub ms: Option<u64>,
    pub method: String,
    pub details: Vec<String>,
}
fn detail(label: &str, out: &Result<u64>) -> String {
    match out {
        Ok(ms) => format!("{label} · {ms} мс"),
        Err(e) => format!("{label} · {e}"),
    }
}
pub fn measure(client: &Client, index: usize, proxy: Option<(u16, String)>) -> Reading {
    let (name, url, host) = SERVICES[index];
    let mut details = vec![];
    let (web, ping, mt) = thread::scope(|s| {
        let ping = s.spawn(|| icmp(host));
        let mt = s.spawn(|| {
            if index == 2 {
                proxy.and_then(|(port, secret)| {
                    Some(
                        mtproto(port, &secret, 2)
                            .or_else(|_| mtproto(port, &secret, 4))
                            .map_err(|_| anyhow::anyhow!("нет ответа")),
                    )
                })
            } else {
                None
            }
        });
        let mut r = https(client, url, STATUS_TIMEOUT);
        details.push(detail(&format!("HTTPS {host}"), &r));
        if index == 2 && r.is_err() {
            r = https(client, "https://telegram.org/", STATUS_TIMEOUT);
            details.push(detail("HTTPS telegram.org", &r));
        }
        (
            r,
            ping.join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("нет ответа"))),
            mt.join().unwrap_or(None),
        )
    });
    details.push(detail("ICMP", &ping));
    if let Some(ref r) = mt {
        details.push(detail("MTProto", r));
    }
    let best = mt
        .and_then(Result::ok)
        .map(|v| (v, "MTProto"))
        .or_else(|| web.ok().map(|v| (v, "HTTPS")))
        .or_else(|| ping.ok().map(|v| (v, "ICMP")));
    Reading {
        service: name.into(),
        ms: best.map(|v| v.0),
        method: best.map_or("Проверка без ответа", |v| v.1).into(),
        details,
    }
}
pub fn proxy_endpoint(l: &Layout) -> Result<(u16, String)> {
    endpoint_file(&l.probe_config())
}
fn endpoint_file(path: &std::path::Path) -> Result<(u16, String)> {
    crate::storage::reject_link(path)?;
    ensure!(
        path.metadata()?.len() <= 256 * 1024,
        "Слишком большой конфиг прокси"
    );
    let value: serde_json::Value = crate::storage::read_json(path)?;
    let port = value["port"]
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
        .filter(|v| *v != 0)
        .context("Проверь порт прокси")?;
    let secret = value["secret"]
        .as_str()
        .context("Отсутствует ключ прокси")?;
    ensure!(
        value["host"] == "127.0.0.1"
            && secret.len() == 32
            && secret.bytes().all(|c| c.is_ascii_hexdigit()),
        "Некорректный конфиг локального прокси"
    );
    Ok((port, secret.into()))
}
/// Probe an external portable TG proxy only when both the executable and the
/// active loopback listener identify it. Its config is never copied or changed.
pub fn external_endpoint() -> Option<(u16, String)> {
    use crate::{host, storage::Component};
    let ids = host::processes(Component::Telegram).ok()?;
    let mut found = None;
    for pid in ids {
        let Ok(image) = host::process_image(pid) else {
            continue;
        };
        if !image
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("TgWsProxy_windows.exe"))
        {
            continue;
        }
        let path = image.parent()?.join("TgWsProxy_data/config.json");
        let Ok(endpoint) = endpoint_file(&path) else {
            continue;
        };
        if host::listener_matches(endpoint.0, |owner| owner == pid) {
            if found.is_some() {
                return None;
            }
            found = Some(endpoint);
        }
    }
    found
}
type AesCtr = ctr::Ctr128BE<aes::Aes256>;
fn cipher(material: &[u8], secret: &[u8]) -> AesCtr {
    let mut h = Sha256::new();
    h.update(&material[..32]);
    h.update(secret);
    AesCtr::new(&h.finalize(), material[32..48].into())
}
pub fn mtproto(port: u16, secret: &str, dc: i16) -> Result<u64> {
    let secret = hex::decode(secret)?;
    ensure!(secret.len() == 16, "Некорректный ключ");
    let start = Instant::now();
    let mut socket =
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2))?;
    socket.set_read_timeout(Some(Duration::from_millis(4800)))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut header = [0u8; 64];
    loop {
        OsRng.fill_bytes(&mut header);
        let tag = u32::from_le_bytes(header[..4].try_into()?);
        if header[0] != 0xef
            && !matches!(
                tag,
                0x44414548
                    | 0x54534f50
                    | 0x20544547
                    | 0x4954504f
                    | 0xeeeeeeee
                    | 0xdddddddd
                    | 0x02010316
            )
            && header[4..8] != [0; 4]
        {
            break;
        }
    }
    let mut pre = header[8..56].to_vec();
    let mut tx = cipher(&pre, &secret);
    pre.reverse();
    let mut rx = cipher(&pre, &secret);
    header[56..60].fill(0xdd);
    header[60..62].copy_from_slice(&dc.to_le_bytes());
    let mut encrypted = header;
    tx.apply_keystream(&mut encrypted);
    header[56..].copy_from_slice(&encrypted[56..]);
    let mut nonce = [0u8; 16];
    OsRng.fill_bytes(&mut nonce);
    let mut padding = vec![0u8; 1 + (header[62] % 15) as usize];
    OsRng.fill_bytes(&mut padding);
    let mut packet = Vec::new();
    packet.extend(((40 + padding.len()) as u32).to_le_bytes());
    packet.extend(0u64.to_le_bytes());
    let dt = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let id = ((dt.as_secs() << 32) | ((dt.subsec_nanos() as u64) << 32) / 1_000_000_000) & !3u64;
    packet.extend(id.to_le_bytes());
    packet.extend(20u32.to_le_bytes());
    packet.extend(0xbe7e8ef1u32.to_le_bytes());
    packet.extend(nonce);
    packet.extend(padding);
    tx.apply_keystream(&mut packet);
    socket.write_all(&header)?;
    socket.write_all(&packet)?;
    let mut length = [0u8; 4];
    socket.read_exact(&mut length)?;
    rx.apply_keystream(&mut length);
    let size = u32::from_le_bytes(length);
    ensure!((56..=4096).contains(&size), "Некорректный ответ MTProto");
    let mut body = vec![0; size as usize];
    socket.read_exact(&mut body)?;
    rx.apply_keystream(&mut body);
    ensure!(
        body[..8] == [0; 8] && body[20..24] == 0x05162463u32.to_le_bytes() && body[24..40] == nonce,
        "Нет подтверждения от дата-центра"
    );
    Ok(start.elapsed().as_millis() as u64)
}
