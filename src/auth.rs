use std::net::IpAddr;
use std::path::Path;
use std::sync::LazyLock;

use qrcode::QrCode;
use qrcode::render::svg;
use rand::Rng;
use regex::Regex;

const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

static KEY_VALID_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9]{10,}$").unwrap());
static VIRTUAL_IFACE_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)vEthernet|WSL|Hyper-V|VirtualBox|VMware|Loopback|QuickFox|TAP|TUN|WireGuard|ZeroTier|Tailscale|VPN|docker|br-|veth|utun|awdl|llw|bridge|anpi",
    )
    .unwrap()
});
static WIFI_IFACE_RX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)WLAN|Wi-?Fi|无线|en0|wlp|wlan").unwrap());
static ETH_IFACE_RX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Ethernet|以太网|en1|enp|eth").unwrap());

pub fn load_or_create_key(path: &Path) -> String {
    if let Ok(raw) = std::fs::read_to_string(path) {
        let trimmed = raw.trim();
        if KEY_VALID_RX.is_match(trimmed) {
            return trimmed.to_string();
        }
    }
    let mut rng = rand::rng();
    let key: String = (0..12)
        .map(|_| {
            let idx = rng.random_range(0..ALPHABET.len());
            ALPHABET[idx] as char
        })
        .collect();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, format!("{key}\n"));
    key
}

pub fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(v4) = v6.to_ipv4_mapped() {
                return v4.is_loopback();
            }
            false
        }
    }
}

pub fn extract_cookie_key(cookie_header: Option<&str>) -> Option<&str> {
    let header = cookie_header?;
    for part in header.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix("cockpit_key=") {
            return Some(val);
        }
    }
    None
}

pub fn lan_addresses() -> Vec<String> {
    let Ok(ifaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut scored: Vec<(u8, String)> = ifaces
        .into_iter()
        .filter_map(|iface| {
            if iface.is_loopback() || VIRTUAL_IFACE_RX.is_match(&iface.name) {
                return None;
            }
            match iface.ip() {
                IpAddr::V4(v4) => {
                    if v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() {
                        return None;
                    }
                    let rank = if WIFI_IFACE_RX.is_match(&iface.name) {
                        0
                    } else if ETH_IFACE_RX.is_match(&iface.name) {
                        1
                    } else {
                        2
                    };
                    Some((rank, v4.to_string()))
                }
                IpAddr::V6(_) => None,
            }
        })
        .collect();

    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut out = Vec::new();
    for (_, ip) in scored {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// Generates a crisp standalone SVG QR code locally with zero CDN dependencies.
pub fn render_qr_svg(content: &str) -> Option<String> {
    let code = QrCode::new(content.as_bytes()).ok()?;
    let svg_str = code
        .render::<svg::Color<'_>>()
        .min_dimensions(220, 220)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build();
    Some(svg_str)
}

pub const DENIED_PAGE: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>Ollama HUD</title>
<style>body{margin:0;min-height:100vh;display:grid;place-items:center;background:#020705;color:#c9f7df;
font:15px/1.6 "Microsoft YaHei UI",sans-serif;padding:16px}div{max-width:420px;border:1px solid rgba(93,255,168,.34);
border-radius:8px;padding:20px}b{color:#5dffa8}</style></head><body><div>
<p><b>Access key required</b><br>Open the HUD on the host computer, select Mobile, and scan the pairing QR code with this device. Your browser will remember the pairing.</p>
<p lang="zh-CN"><b>需要访问密钥</b><br>在运行 HUD 的电脑上打开面板，选择「手机」，然后用此设备扫描配对二维码。浏览器会记住配对状态。</p></div></body></html>"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn generates_valid_offline_qr_svg() {
        let svg = render_qr_svg("http://192.168.1.5:8765/?key=abc123def456").unwrap();
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
    }

    #[test]
    fn cookie_and_loopback_checks() {
        assert_eq!(
            extract_cookie_key(Some("foo=1; cockpit_key=abc123def456; bar=2")),
            Some("abc123def456")
        );
        assert!(is_loopback(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(is_loopback(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        assert!(is_loopback(IpAddr::V6("::ffff:127.0.0.1".parse().unwrap())));
        assert!(!is_loopback(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10))));
    }

    #[test]
    fn key_persists_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".cockpit-key");
        let k1 = load_or_create_key(&path);
        assert_eq!(k1.len(), 12);
        let k2 = load_or_create_key(&path);
        assert_eq!(k1, k2);
    }
}
