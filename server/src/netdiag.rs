//! One-shot network diagnostics at startup: LAN addresses, Tailscale state,
//! and a firewall warning when binding to 0.0.0.0.
//! Best effort only: any failure is logged and never blocks server startup.

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EndpointKind {
    Lan,
    TailscaleDns,
    TailscaleIp,
    Loopback,
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkEndpoint {
    pub url: String,
    pub kind: EndpointKind,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkEndpointsResponse {
    #[serde(default)]
    pub server_id: String,
    #[serde(default)]
    pub server_name: String,
    #[serde(default)]
    pub endpoints: Vec<NetworkEndpoint>,
    #[serde(default)]
    pub tailscale_connected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magic_dns: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TailscaleSnapshot {
    pub installed: bool,
    pub backend_state: Option<String>,
    pub connected: bool,
    pub ipv4: Option<String>,
    pub magic_dns: Option<String>,
    pub tailnet_name: Option<String>,
}

const TAILSCALE_CACHE_TTL: Duration = Duration::from_secs(5);

fn tailscale_cache() -> &'static Mutex<Option<(Instant, TailscaleSnapshot)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, TailscaleSnapshot)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn run_output(bin: &str, args: &[&str]) -> Option<std::process::Output> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output().ok()
}

fn tailscale_bin() -> Option<PathBuf> {
    let on_path = PathBuf::from("tailscale");
    if run_output("tailscale", &["--version"]).is_some() {
        return Some(on_path);
    }
    #[cfg(target_os = "windows")]
    {
        let install = PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe");
        if install.exists() {
            return Some(install);
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let install = PathBuf::from("/usr/bin/tailscale");
        if install.exists() {
            return Some(install);
        }
    }
    None
}

fn tailscale_ip(bin: &PathBuf) -> Option<String> {
    let out = run_output(&bin.to_string_lossy(), &["ip", "-4"])?;
    if !out.status.success() {
        return None;
    }
    let ip = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)?;
    Some(ip)
}

/// Pure parser for `tailscale status --json` output.
pub fn parse_tailscale_status_json(raw: &str) -> TailscaleSnapshot {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return TailscaleSnapshot {
            installed: true,
            ..Default::default()
        };
    };

    let backend_state = v
        .get("BackendState")
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let self_node = v.get("Self");
    let self_online = self_node
        .and_then(|s| s.get("Online"))
        .and_then(|b| b.as_bool());

    let ipv4 = self_node
        .and_then(|s| s.get("TailscaleIPs"))
        .and_then(|arr| arr.as_array())
        .and_then(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str())
                .map(str::trim)
                .find(|s| s.parse::<Ipv4Addr>().is_ok())
                .map(str::to_string)
        });

    let magic_dns = self_node
        .and_then(|s| s.get("DNSName"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let tailnet_name = v
        .get("CurrentTailnet")
        .and_then(|t| t.get("Name"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            v.get("MagicDNSSuffix")
                .and_then(|s| s.as_str())
                .map(|s| s.trim().trim_end_matches('.').to_string())
                .filter(|s| !s.is_empty())
        });

    let connected = backend_state.as_deref() == Some("Running")
        && (self_online.unwrap_or(false) || ipv4.is_some());

    TailscaleSnapshot {
        installed: true,
        backend_state,
        connected,
        ipv4,
        magic_dns,
        tailnet_name,
    }
}

/// Returns a 5s TTL cached snapshot of the local Tailscale CLI status.
pub fn tailscale_snapshot() -> TailscaleSnapshot {
    if let Ok(guard) = tailscale_cache().lock() {
        if let Some((captured_at, ref snap)) = *guard {
            if captured_at.elapsed() < TAILSCALE_CACHE_TTL {
                return snap.clone();
            }
        }
    }

    let snap = match tailscale_bin() {
        Some(bin) => {
            let mut s = match run_output(&bin.to_string_lossy(), &["status", "--json"]) {
                Some(out) if !out.stdout.is_empty() => {
                    parse_tailscale_status_json(&String::from_utf8_lossy(&out.stdout))
                }
                _ => TailscaleSnapshot {
                    installed: true,
                    ..Default::default()
                },
            };
            if s.ipv4.is_none() {
                s.ipv4 = tailscale_ip(&bin);
                if s.backend_state.as_deref() == Some("Running") && s.ipv4.is_some() {
                    s.connected = true;
                }
            }
            s
        }
        None => TailscaleSnapshot::default(),
    };

    if let Ok(mut guard) = tailscale_cache().lock() {
        *guard = Some((Instant::now(), snap.clone()));
    }
    snap
}

/// Returns the active Tailscale IPv4 address if Tailscale is installed and connected.
pub fn tailscale_ipv4() -> Option<String> {
    tailscale_snapshot().ipv4
}

pub fn lan_ipv4() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let script = r#"Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -notlike '169.254*' } | Select-Object -ExpandProperty IPAddress"#;
        let out = match run_output("powershell", &["-NoProfile", "-Command", script]) {
            Some(out) if out.status.success() => out,
            _ => return Vec::new(),
        };
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && l.contains('.'))
            .map(str::to_string)
            .collect()
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut ips = Vec::new();
        if let Some(out) = run_output("ip", &["-4", "-o", "addr", "show", "scope", "global"]) {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let tokens: Vec<&str> = line.split_whitespace().collect();
                    if let Some(pos) = tokens.iter().position(|&t| t == "inet") {
                        if let Some(cidr) = tokens.get(pos + 1) {
                            let ip = cidr.split('/').next().unwrap_or("").trim();
                            if !ip.is_empty()
                                && !ip.starts_with("127.")
                                && !ip.starts_with("169.254.")
                                && ip.parse::<Ipv4Addr>().is_ok()
                                && !ips.iter().any(|existing| existing == ip)
                            {
                                ips.push(ip.to_string());
                            }
                        }
                    }
                }
            }
        }
        if ips.is_empty() {
            if let Some(out) = run_output("hostname", &["-I"]) {
                if out.status.success() {
                    for token in String::from_utf8_lossy(&out.stdout).split_whitespace() {
                        let ip = token.trim();
                        if !ip.starts_with("127.")
                            && !ip.starts_with("169.254.")
                            && ip.parse::<Ipv4Addr>().is_ok()
                            && !ips.iter().any(|existing| existing == ip)
                        {
                            ips.push(ip.to_string());
                        }
                    }
                }
            }
        }
        ips
    }
}

fn parse_host_and_port(url: &str) -> Option<(String, Option<u16>)> {
    let trimmed = url.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("HTTP://"))
        .unwrap_or(trimmed);
    let authority = rest.split('/').next()?;
    if authority.is_empty() {
        return None;
    }
    if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open.find(']')?;
        let host = after_open[..close]
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let port = after_open[close + 1..]
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok());
        return Some((host, port));
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => Some((
            h.trim_end_matches('.').to_ascii_lowercase(),
            p.parse::<u16>().ok(),
        )),
        _ => Some((authority.trim_end_matches('.').to_ascii_lowercase(), None)),
    }
}

fn classify_endpoint_kind(url: &str) -> EndpointKind {
    let Some((host, _)) = parse_host_and_port(url) else {
        return EndpointKind::Other;
    };
    if host == "localhost" || host.ends_with(".localhost") || host == "0.0.0.0" || host == "::" {
        return EndpointKind::Loopback;
    }
    if host.ends_with(".ts.net") {
        return EndpointKind::TailscaleDns;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            if v4.is_loopback() || v4.is_unspecified() {
                EndpointKind::Loopback
            } else {
                let [a, b, _, _] = v4.octets();
                if a == 100 && (b & 0xC0) == 64 {
                    EndpointKind::TailscaleIp
                } else if v4.is_private() || v4.is_link_local() {
                    EndpointKind::Lan
                } else {
                    EndpointKind::Other
                }
            }
        }
        Ok(IpAddr::V6(v6)) => {
            if v6.is_loopback() || v6.is_unspecified() {
                EndpointKind::Loopback
            } else {
                let seg = v6.segments();
                if seg[0] == 0xfd7a && seg[1] == 0x115c && seg[2] == 0xa1e0 {
                    EndpointKind::TailscaleIp
                } else if (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 {
                    EndpointKind::Lan
                } else {
                    EndpointKind::Other
                }
            }
        }
        Err(_) => EndpointKind::Other,
    }
}

fn endpoint_priority(kind: &EndpointKind) -> u8 {
    match kind {
        EndpointKind::Lan => 0,
        EndpointKind::TailscaleDns => 1,
        EndpointKind::TailscaleIp => 2,
        EndpointKind::Other => 3,
        EndpointKind::Loopback => 4,
    }
}

fn is_wildcard_host(host: &str) -> bool {
    let trimmed = host.trim();
    trimmed == "0.0.0.0" || trimmed == "::" || trimmed.eq_ignore_ascii_case("auto")
}

fn format_url_for_host_port(host: &str, port: u16) -> String {
    let h = host.trim().trim_end_matches('.');
    if h.contains(':') && !h.starts_with('[') {
        format!("http://[{}]:{}", h, port)
    } else {
        format!("http://{}:{}", h, port)
    }
}

fn build_advertised_urls_inner(
    host: &str,
    port: u16,
    extra_urls: &[String],
    lan_ips: &[String],
    snapshot: &TailscaleSnapshot,
) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    let mut push_unique = |raw: String| {
        let trimmed = raw.trim().trim_end_matches('/').to_string();
        if trimmed.is_empty() {
            return;
        }
        let normalized = if let Some((h, p)) = parse_host_and_port(&trimmed) {
            if let Some(port_num) = p {
                format_url_for_host_port(&h, port_num)
            } else {
                format_url_for_host_port(&h, port)
            }
        } else {
            trimmed
        };
        if !urls
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&normalized))
        {
            urls.push(normalized);
        }
    };

    if is_wildcard_host(host) {
        for ip in lan_ips {
            let trimmed = ip.trim();
            if trimmed.is_empty() || trimmed == "0.0.0.0" {
                continue;
            }
            let url = format_url_for_host_port(trimmed, port);
            if classify_endpoint_kind(&url) != EndpointKind::Loopback {
                push_unique(url);
            }
        }
        if let Some(ref dns) = snapshot.magic_dns {
            if !dns.is_empty() {
                push_unique(format_url_for_host_port(dns, port));
            }
        }
        if let Some(ref ip) = snapshot.ipv4 {
            if !ip.is_empty() {
                push_unique(format_url_for_host_port(ip, port));
            }
        }
    } else {
        let primary = format_url_for_host_port(host, port);
        push_unique(primary.clone());
        if let (Some(ref ts_ip), Some(ref dns)) = (&snapshot.ipv4, &snapshot.magic_dns) {
            if host.trim().eq_ignore_ascii_case(ts_ip.trim()) && !dns.is_empty() {
                push_unique(format_url_for_host_port(dns, port));
            }
        }
    }

    for extra in extra_urls {
        let trimmed = extra.trim();
        if trimmed.is_empty() {
            continue;
        }
        push_unique(trimmed.to_string());
        if let (Some(ref ts_ip), Some(ref dns)) = (&snapshot.ipv4, &snapshot.magic_dns) {
            if let Some((h, p)) = parse_host_and_port(trimmed) {
                if h.eq_ignore_ascii_case(ts_ip.trim()) && !dns.is_empty() {
                    push_unique(format_url_for_host_port(dns, p.unwrap_or(port)));
                }
            }
        }
    }

    urls.sort_by_key(|u| endpoint_priority(&classify_endpoint_kind(u)));
    urls
}

pub fn advertised_http_urls(host: &str, port: u16) -> Vec<String> {
    advertised_http_urls_with_extra(host, port, &[])
}

pub fn advertised_http_urls_with_extra(
    host: &str,
    port: u16,
    extra_urls: &[String],
) -> Vec<String> {
    let lan_ips = if is_wildcard_host(host) {
        lan_ipv4()
    } else {
        Vec::new()
    };
    let snapshot = tailscale_snapshot();
    build_advertised_urls_inner(host, port, extra_urls, &lan_ips, &snapshot)
}

pub fn network_endpoints_for_server(
    host: &str,
    port: u16,
    extra_remote_urls: &[String],
) -> (Vec<NetworkEndpoint>, TailscaleSnapshot) {
    let lan_ips = if is_wildcard_host(host) {
        lan_ipv4()
    } else {
        Vec::new()
    };
    let snapshot = tailscale_snapshot();
    let urls = build_advertised_urls_inner(host, port, extra_remote_urls, &lan_ips, &snapshot);
    let endpoints = urls
        .into_iter()
        .map(|url| {
            let kind = classify_endpoint_kind(&url);
            NetworkEndpoint { url, kind }
        })
        .collect();
    (endpoints, snapshot)
}

pub fn log_startup_diagnostics(host: &str, port: u16, api_tokens: &[String]) {
    if host != "127.0.0.1" && api_tokens.is_empty() {
        tracing::error!(
            "host={} allows non-local access but no API tokens are configured: \
             unauthenticated reads, writes, and deletes are enabled. Set \
             [auth] tokens in config.toml before remote use.",
            host
        );
    } else if !api_tokens.is_empty() {
        tracing::info!(
            "API auth enabled: {} token(s) configured; /api/v1/health stays open.",
            api_tokens.len()
        );
    }

    if is_wildcard_host(host) {
        tracing::warn!(
            "bound to {}:{}: the listener is reachable on every IPv4 interface \
             (LAN and Tailscale). Restrict inbound traffic with a Windows Firewall rule, \
             see docs/REMOTE_ACCESS.md.",
            host,
            port
        );
    } else {
        tracing::info!("bound to {}:{}", host, port);
    }

    let lan = lan_ipv4();
    if !lan.is_empty() {
        tracing::info!("LAN IPv4 addresses: {}", lan.join(", "));
    }

    let snapshot = tailscale_snapshot();
    if !snapshot.installed {
        tracing::info!(
            "Tailscale CLI not found: remote access over Tailscale is unavailable; \
             local and LAN access are unaffected."
        );
        return;
    }

    if snapshot.connected {
        let ip = snapshot.ipv4.as_deref().unwrap_or("<unknown>");
        if let Some(ref dns) = snapshot.magic_dns {
            tracing::info!(
                "Tailscale: connected as {} ({}). Clients can use http://{}:{}/api/v1 \
                 or http://{}:{}/api/v1 (ws://{}:{}/api/v1/ws).",
                dns,
                ip,
                dns,
                port,
                ip,
                port,
                dns,
                port
            );
        } else {
            tracing::info!(
                "Tailscale: connected as {}. Clients can use http://{}:{}/api/v1 \
                 and ws://{}:{}/api/v1/ws.",
                ip,
                ip,
                port,
                ip,
                port
            );
        }
    } else if let (Some(ip), Some(state)) = (&snapshot.ipv4, &snapshot.backend_state) {
        tracing::warn!(
            "Tailscale: installed (state={}), assigned IP {} — tunnel not \
             connected, remote devices cannot reach the server until Tailscale \
             is connected.",
            state,
            ip
        );
    } else if let Some(state) = &snapshot.backend_state {
        tracing::warn!(
            "Tailscale: installed (state={}), no IPv4 address reported.",
            state
        );
    } else if let Some(ip) = &snapshot.ipv4 {
        tracing::warn!("Tailscale: installed, IP {} reported, state unknown.", ip);
    } else {
        tracing::info!("Tailscale: installed but not logged in or connected.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tailscale_status_json_variants() {
        let running = r#"{
            "BackendState": "Running",
            "MagicDNSSuffix": "tail738802.ts.net",
            "CurrentTailnet": { "Name": "my-tailnet.example" },
            "Self": {
                "Online": true,
                "TailscaleIPs": ["100.78.60.25", "fd7a:115c:a1e0::1"],
                "DNSName": "uwupc.tail738802.ts.net."
            }
        }"#;
        let snap = parse_tailscale_status_json(running);
        assert!(snap.installed);
        assert!(snap.connected);
        assert_eq!(snap.backend_state.as_deref(), Some("Running"));
        assert_eq!(snap.ipv4.as_deref(), Some("100.78.60.25"));
        assert_eq!(snap.magic_dns.as_deref(), Some("uwupc.tail738802.ts.net"));
        assert_eq!(snap.tailnet_name.as_deref(), Some("my-tailnet.example"));

        let stopped = r#"{
            "BackendState": "Stopped",
            "Self": {
                "Online": false,
                "TailscaleIPs": ["100.78.60.25"],
                "DNSName": "uwupc.tail738802.ts.net."
            }
        }"#;
        let snap = parse_tailscale_status_json(stopped);
        assert!(snap.installed);
        assert!(!snap.connected);
        assert_eq!(snap.backend_state.as_deref(), Some("Stopped"));
        assert_eq!(snap.ipv4.as_deref(), Some("100.78.60.25"));
        assert_eq!(snap.magic_dns.as_deref(), Some("uwupc.tail738802.ts.net"));

        let needs_login = r#"{
            "BackendState": "NeedsLogin",
            "Self": { "Online": false, "TailscaleIPs": [] }
        }"#;
        let snap = parse_tailscale_status_json(needs_login);
        assert!(snap.installed);
        assert!(!snap.connected);
        assert_eq!(snap.backend_state.as_deref(), Some("NeedsLogin"));
        assert!(snap.ipv4.is_none());
        assert!(snap.magic_dns.is_none());

        let invalid = parse_tailscale_status_json("not valid json");
        assert!(invalid.installed);
        assert!(!invalid.connected);
        assert!(invalid.ipv4.is_none());
        assert!(invalid.magic_dns.is_none());
    }

    #[test]
    fn build_advertised_urls_pairs_magic_dns_and_prioritizes() {
        let snap = TailscaleSnapshot {
            installed: true,
            backend_state: Some("Running".into()),
            connected: true,
            ipv4: Some("100.78.60.25".into()),
            magic_dns: Some("uwupc.tail738802.ts.net".into()),
            tailnet_name: Some("tail738802.ts.net".into()),
        };

        // Wildcard bind: LAN + MagicDNS + Tailscale IP, no loopback
        let wildcard = build_advertised_urls_inner(
            "0.0.0.0",
            8083,
            &[],
            &["127.0.0.1".into(), "192.168.1.50".into()],
            &snap,
        );
        assert_eq!(
            wildcard,
            vec![
                "http://192.168.1.50:8083".to_string(),
                "http://uwupc.tail738802.ts.net:8083".to_string(),
                "http://100.78.60.25:8083".to_string(),
            ]
        );

        // Explicit Tailscale IP bind also includes MagicDNS
        let explicit = build_advertised_urls_inner("100.78.60.25", 8083, &[], &[], &snap);
        assert_eq!(
            explicit,
            vec![
                "http://uwupc.tail738802.ts.net:8083".to_string(),
                "http://100.78.60.25:8083".to_string(),
            ]
        );

        // Embedded server local + remote Tailscale listener expands MagicDNS alongside IP
        let embedded = build_advertised_urls_inner(
            "127.0.0.1",
            8085,
            &["http://100.78.60.25:8085".into()],
            &[],
            &snap,
        );
        assert_eq!(
            embedded,
            vec![
                "http://uwupc.tail738802.ts.net:8085".to_string(),
                "http://100.78.60.25:8085".to_string(),
                "http://127.0.0.1:8085".to_string(),
            ]
        );
    }
}
