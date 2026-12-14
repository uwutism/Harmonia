//! One-shot network diagnostics at startup: LAN addresses, Tailscale state,
//! and a firewall warning when binding to 0.0.0.0.
//! Best effort only: any failure is logged and never blocks server startup.

use std::path::PathBuf;
use std::process::Command;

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
    let install = PathBuf::from(r"C:\Program Files\Tailscale\tailscale.exe");
    if install.exists() {
        return Some(install);
    }
    None
}

fn tailscale_ip(bin: &PathBuf) -> Option<String> {
    let out = run_output(&bin.to_string_lossy(), &["ip", "-4"])?;
    if !out.status.success() {
        return None;
    }
    let ip = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if ip.is_empty() {
        None
    } else {
        Some(ip)
    }
}

/// Returns the active Tailscale IPv4 address if Tailscale is installed and connected.
pub fn tailscale_ipv4() -> Option<String> {
    let bin = tailscale_bin()?;
    tailscale_ip(&bin)
}

fn tailscale_state(bin: &PathBuf) -> Option<String> {
    let out = run_output(&bin.to_string_lossy(), &["status", "--json"])?;
    let v: serde_json::Value = serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).ok()?;
    v.get("BackendState")
        .and_then(|s| s.as_str())
        .map(str::to_string)
}

pub fn lan_ipv4() -> Vec<String> {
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

pub fn advertised_http_urls(host: &str, port: u16) -> Vec<String> {
    if host != "0.0.0.0" && host != "::" {
        return vec![format!("http://{}:{}", host, port)];
    }
    let mut urls = Vec::new();
    for ip in lan_ipv4() {
        if ip != "0.0.0.0" {
            let u = format!("http://{}:{}", ip, port);
            if !urls.contains(&u) {
                urls.push(u);
            }
        }
    }
    if let Some(bin) = tailscale_bin() {
        if let Some(ip) = tailscale_ip(&bin) {
            let u = format!("http://{}:{}", ip, port);
            if !urls.contains(&u) {
                urls.push(u);
            }
        }
    }
    urls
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

    if host == "0.0.0.0" {
        tracing::warn!(
            "bound to 0.0.0.0:{}: the listener is reachable on every IPv4 interface \
             (LAN and Tailscale). Restrict inbound traffic with a Windows Firewall rule, \
             see docs/REMOTE_ACCESS.md.",
            port
        );
    } else {
        tracing::info!("bound to {}:{}", host, port);
    }

    let lan = lan_ipv4();
    if !lan.is_empty() {
        tracing::info!("LAN IPv4 addresses: {}", lan.join(", "));
    }

    match tailscale_bin() {
        Some(bin) => match (tailscale_ip(&bin), tailscale_state(&bin)) {
            (Some(ip), Some(state)) if state == "OnLine" => {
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
            (Some(ip), Some(state)) => {
                tracing::warn!(
                    "Tailscale: installed (state={}), assigned IP {} — tunnel not \
                     connected, remote devices cannot reach the server until Tailscale \
                     is connected.",
                    state,
                    ip
                );
            }
            (_, Some(state)) => {
                tracing::warn!(
                    "Tailscale: installed (state={}), no IPv4 address reported.",
                    state
                );
            }
            (Some(ip), None) => {
                tracing::warn!("Tailscale: installed, IP {} reported, state unknown.", ip);
            }
            (None, None) => {
                tracing::info!("Tailscale: installed but not logged in or connected.");
            }
        },
        None => {
            tracing::info!(
                "Tailscale CLI not found: remote access over Tailscale is unavailable; \
                 local and LAN access are unaffected."
            );
        }
    }
}
