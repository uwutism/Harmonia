//! Local Tailscale CLI probe and peer candidate helper.
//!
//! Parses `tailscale status --json` using `serde_json::Value` only so this module compiles
//! across all desktop feature flags (`serde` derive is optional/`lite`-only in `Cargo.toml`).

use std::collections::HashSet;
use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

const MAX_CANDIDATE_URLS: usize = 48;
const TAILSCALE_DOWNLOAD_URL: &str = "https://tailscale.com/download";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailscalePeer {
    pub host_name: String,
    pub dns_name: Option<String>,
    pub ipv4: Option<String>,
    pub online: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalTailscaleStatus {
    pub installed: bool,
    pub connected: bool,
    pub backend_state: String,
    pub self_ip: Option<String>,
    pub self_dns: Option<String>,
    pub peers: Vec<TailscalePeer>,
}

impl Default for LocalTailscaleStatus {
    fn default() -> Self {
        Self {
            installed: false,
            connected: false,
            backend_state: "NotInstalled".to_string(),
            self_ip: None,
            self_dns: None,
            peers: Vec::new(),
        }
    }
}

impl LocalTailscaleStatus {
    /// Returns the preferred reachable address for this host (MagicDNS when available, else IPv4).
    pub fn preferred_address(&self) -> Option<&str> {
        self.self_dns
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.self_ip.as_deref().filter(|s| !s.trim().is_empty()))
    }
}

fn clean_dns_name(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn extract_ipv4(node: &serde_json::Value) -> Option<String> {
    let ips = node.get("TailscaleIPs")?.as_array()?;
    ips.iter()
        .filter_map(|v| v.as_str())
        .map(str::trim)
        .find(|ip| !ip.is_empty() && ip.contains('.') && !ip.contains(':'))
        .map(ToString::to_string)
        .or_else(|| {
            ips.iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .find(|ip| !ip.is_empty())
                .map(ToString::to_string)
        })
}

/// Parses the JSON stdout of `tailscale status --json`.
pub fn parse_status_json(raw: &str) -> LocalTailscaleStatus {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(raw) else {
        return LocalTailscaleStatus {
            installed: true,
            connected: false,
            backend_state: "Unknown".to_string(),
            self_ip: None,
            self_dns: None,
            peers: Vec::new(),
        };
    };

    let backend_state = root
        .get("BackendState")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown")
        .trim()
        .to_string();

    let self_node = root.get("Self");
    let self_online = self_node
        .and_then(|n| n.get("Online"))
        .and_then(|v| v.as_bool())
        .unwrap_or(backend_state == "Running");
    let self_ip = self_node.and_then(extract_ipv4);
    let self_dns =
        self_node.and_then(|n| clean_dns_name(n.get("DNSName").and_then(|v| v.as_str())));

    let mut peers = Vec::new();
    if let Some(peer_map) = root.get("Peer").and_then(|v| v.as_object()) {
        for peer_val in peer_map.values() {
            let online = peer_val
                .get("Online")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !online {
                continue;
            }
            let host_name = peer_val
                .get("HostName")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let dns_name = clean_dns_name(peer_val.get("DNSName").and_then(|v| v.as_str()));
            let ipv4 = extract_ipv4(peer_val);
            if dns_name.is_some() || ipv4.is_some() {
                peers.push(TailscalePeer {
                    host_name,
                    dns_name,
                    ipv4,
                    online,
                });
            }
        }
    }
    peers.sort_by(|a, b| a.host_name.cmp(&b.host_name));

    let connected =
        backend_state == "Running" && self_online && (self_ip.is_some() || self_dns.is_some());

    LocalTailscaleStatus {
        installed: true,
        connected,
        backend_state,
        self_ip,
        self_dns,
        peers,
    }
}

fn find_tailscale_exe() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let standard = r"C:\Program Files\Tailscale\tailscale.exe";
        if std::path::Path::new(standard).exists() {
            return Some(standard.to_string());
        }
    }
    Some("tailscale".to_string())
}

fn run_hidden_command(program: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output()
}

/// Probes the local Tailscale daemon via `tailscale status --json`.
pub fn probe_local_status() -> LocalTailscaleStatus {
    let candidates: Vec<&str> = {
        #[cfg(target_os = "windows")]
        {
            vec![r"C:\Program Files\Tailscale\tailscale.exe", "tailscale"]
        }
        #[cfg(not(target_os = "windows"))]
        {
            vec!["tailscale"]
        }
    };

    for exe in candidates {
        match run_hidden_command(exe, &["status", "--json"]) {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                if stdout.trim().is_empty() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    if !stderr.trim().is_empty() {
                        return LocalTailscaleStatus {
                            installed: true,
                            connected: false,
                            backend_state: "Stopped".to_string(),
                            self_ip: None,
                            self_dns: None,
                            peers: Vec::new(),
                        };
                    }
                    continue;
                }
                return parse_status_json(&stdout);
            }
            Err(_) => continue,
        }
    }

    LocalTailscaleStatus::default()
}

/// Generates deduplicated `http://<dns|ip>:<port>` candidate URLs for self and online peers.
pub fn peer_candidate_urls(status: &LocalTailscaleStatus, ports: &[u16]) -> Vec<String> {
    if !status.connected || ports.is_empty() {
        return Vec::new();
    }

    let mut urls = Vec::new();
    let mut seen = HashSet::new();

    let mut push_host = |host: &str| {
        let host = host.trim().trim_end_matches('.');
        if host.is_empty() {
            return;
        }
        for &port in ports {
            if urls.len() >= MAX_CANDIDATE_URLS {
                return;
            }
            let url = format!("http://{}:{}", host, port);
            if seen.insert(url.clone()) {
                urls.push(url);
            }
        }
    };

    if let Some(ref dns) = status.self_dns {
        push_host(dns);
    }
    if let Some(ref ip) = status.self_ip {
        push_host(ip);
    }
    for peer in &status.peers {
        if !peer.online {
            continue;
        }
        if let Some(ref dns) = peer.dns_name {
            push_host(dns);
        }
        if let Some(ref ip) = peer.ipv4 {
            push_host(ip);
        }
    }

    urls
}

/// Non-blocking launch/connect helper for the UI action button.
pub fn launch_or_connect(installed: bool) -> Result<String, String> {
    if !installed {
        #[cfg(target_os = "windows")]
        {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "start", "", TAILSCALE_DOWNLOAD_URL]);
            cmd.creation_flags(CREATE_NO_WINDOW);
            cmd.spawn()
                .map_err(|e| format!("Failed to open browser: {}", e))?;
        }
        #[cfg(target_os = "macos")]
        {
            Command::new("open")
                .arg(TAILSCALE_DOWNLOAD_URL)
                .spawn()
                .map_err(|e| format!("Failed to open browser: {}", e))?;
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            Command::new("xdg-open")
                .arg(TAILSCALE_DOWNLOAD_URL)
                .spawn()
                .map_err(|e| format!("Failed to open browser: {}", e))?;
        }
        return Ok(TAILSCALE_DOWNLOAD_URL.to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let ipn = r"C:\Program Files\Tailscale\tailscale-ipn.exe";
        if std::path::Path::new(ipn).exists() {
            let mut cmd = Command::new(ipn);
            cmd.creation_flags(CREATE_NO_WINDOW);
            if cmd.spawn().is_ok() {
                return Ok("tailscale-ipn".to_string());
            }
        }
    }

    let exe = find_tailscale_exe().unwrap_or_else(|| "tailscale".to_string());
    let mut cmd = Command::new(exe);
    cmd.arg("up");
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map_err(|e| format!("Failed to launch tailscale up: {}", e))?;
    Ok("tailscale up".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_running_status_strips_trailing_dot_and_filters_offline_peers() {
        let json = r#"{
            "BackendState": "Running",
            "Self": {
                "Online": true,
                "HostName": "desktop-pc",
                "DNSName": "desktop-pc.tailnet.ts.net.",
                "TailscaleIPs": ["100.78.60.25", "fd7a:115c:a1e0::1"]
            },
            "Peer": {
                "nodekey:1": {
                    "Online": true,
                    "HostName": "home-nas",
                    "DNSName": "home-nas.tailnet.ts.net.",
                    "TailscaleIPs": ["100.64.0.42"]
                },
                "nodekey:2": {
                    "Online": false,
                    "HostName": "offline-laptop",
                    "DNSName": "offline.tailnet.ts.net.",
                    "TailscaleIPs": ["100.64.0.99"]
                }
            }
        }"#;

        let st = parse_status_json(json);
        assert!(st.installed);
        assert!(st.connected);
        assert_eq!(st.backend_state, "Running");
        assert_eq!(st.self_ip.as_deref(), Some("100.78.60.25"));
        assert_eq!(st.self_dns.as_deref(), Some("desktop-pc.tailnet.ts.net"));
        assert_eq!(st.preferred_address(), Some("desktop-pc.tailnet.ts.net"));
        assert_eq!(st.peers.len(), 1);
        assert_eq!(st.peers[0].host_name, "home-nas");
        assert_eq!(
            st.peers[0].dns_name.as_deref(),
            Some("home-nas.tailnet.ts.net")
        );
        assert_eq!(st.peers[0].ipv4.as_deref(), Some("100.64.0.42"));
    }

    #[test]
    fn parse_stopped_and_needs_login_states_are_disconnected() {
        let stopped = r#"{
            "BackendState": "Stopped",
            "Self": {
                "Online": false,
                "TailscaleIPs": ["100.78.60.25"],
                "DNSName": "pc.tailnet.ts.net."
            }
        }"#;
        let st_stopped = parse_status_json(stopped);
        assert!(st_stopped.installed);
        assert!(!st_stopped.connected);
        assert_eq!(st_stopped.backend_state, "Stopped");

        let needs_login = r#"{
            "BackendState": "NeedsLogin",
            "Self": {
                "Online": false,
                "TailscaleIPs": [],
                "DNSName": ""
            }
        }"#;
        let st_login = parse_status_json(needs_login);
        assert!(st_login.installed);
        assert!(!st_login.connected);
        assert_eq!(st_login.backend_state, "NeedsLogin");
    }

    #[test]
    fn peer_candidate_urls_generates_http_urls_and_respects_cap() {
        let mut peers = Vec::new();
        for i in 1..=40 {
            peers.push(TailscalePeer {
                host_name: format!("node-{}", i),
                dns_name: Some(format!("node-{}.tailnet.ts.net", i)),
                ipv4: Some(format!("100.64.0.{}", i)),
                online: true,
            });
        }
        let st = LocalTailscaleStatus {
            installed: true,
            connected: true,
            backend_state: "Running".to_string(),
            self_ip: Some("100.78.60.25".to_string()),
            self_dns: Some("self.tailnet.ts.net".to_string()),
            peers,
        };

        let urls = peer_candidate_urls(&st, &[8083, 8085]);
        assert_eq!(urls.len(), MAX_CANDIDATE_URLS);
        assert_eq!(urls[0], "http://self.tailnet.ts.net:8083");
        assert_eq!(urls[1], "http://self.tailnet.ts.net:8085");
        assert_eq!(urls[2], "http://100.78.60.25:8083");
        assert!(urls.iter().all(|u| u.starts_with("http://")));
    }
}
