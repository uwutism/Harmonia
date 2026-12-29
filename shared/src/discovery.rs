use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

use crate::error::SharedError;
use crate::models::{
    DiscoveredServer, DiscoveryBeacon, EndpointKind, ServerHealth, DISCOVERY_DEFAULT_PORT,
    DISCOVERY_PROBE_MAGIC,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerUrlError {
    Empty,
    UnsupportedTls,
    UnsupportedScheme(String),
    Invalid(String),
}

impl std::fmt::Display for ServerUrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "server URL is empty"),
            Self::UnsupportedTls => write!(
                f,
                "HTTPS/WSS is not supported without verified TLS configuration; use plain http://"
            ),
            Self::UnsupportedScheme(s) => {
                write!(f, "unsupported URL scheme '{}'; use http://", s)
            }
            Self::Invalid(msg) => write!(f, "{}", msg),
        }
    }
}

/// Normalizes a server address or `host[:port]` string into canonical `http://host:port`.
/// Rejects `https://` and `wss://` explicitly without silent downgrade.
/// When no scheme is provided and no explicit port is present, defaults to port `8083`.
pub fn normalize_http_server_url(raw: &str) -> Result<String, ServerUrlError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(ServerUrlError::Empty);
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("wss://") {
        return Err(ServerUrlError::UnsupportedTls);
    }

    let candidate = if let Some(scheme_pos) = trimmed.find("://") {
        let scheme = &trimmed[..scheme_pos];
        if !scheme.eq_ignore_ascii_case("http") {
            return Err(ServerUrlError::UnsupportedScheme(scheme.to_string()));
        }
        trimmed.to_string()
    } else {
        // Bare host or host:port (strip optional trailing path after host)
        let host_part = trimmed.split('/').next().unwrap_or(trimmed);
        let with_scheme = format!("http://{}", trimmed);
        let parsed = url::Url::parse(&with_scheme)
            .map_err(|e| ServerUrlError::Invalid(format!("{}: {}", trimmed, e)))?;
        if parsed.port().is_none() && !host_part.contains(':') {
            format!("http://{}:8083", host_part)
        } else {
            with_scheme
        }
    };

    let mut parsed = url::Url::parse(&candidate)
        .map_err(|e| ServerUrlError::Invalid(format!("{}: {}", trimmed, e)))?;
    if parsed.scheme() != "http" {
        return Err(ServerUrlError::UnsupportedScheme(
            parsed.scheme().to_string(),
        ));
    }
    let Some(host) = parsed.host_str() else {
        return Err(ServerUrlError::Empty);
    };
    if host.is_empty() {
        return Err(ServerUrlError::Empty);
    }
    let stripped_host = host.trim_end_matches('.');
    if stripped_host.is_empty() {
        return Err(ServerUrlError::Empty);
    }
    if stripped_host.len() != host.len() {
        let owned = stripped_host.to_string();
        parsed
            .set_host(Some(&owned))
            .map_err(|e| ServerUrlError::Invalid(format!("{}: {}", trimmed, e)))?;
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

/// Merges and deduplicates endpoint URLs while preserving priority order.
pub fn merge_endpoints(primary: &str, existing: &[String], discovered: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in std::iter::once(primary)
        .chain(existing.iter().map(String::as_str))
        .chain(discovered.iter().map(String::as_str))
    {
        if let Ok(norm) = normalize_http_server_url(raw) {
            if seen.insert(norm.clone()) {
                out.push(norm);
            }
        }
    }
    out
}

const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Returns `true` when `url` points to a Tailscale CGNAT IPv4 (`100.64.0.0/10`),
/// Tailscale IPv6 ULA (`fd7a:115c:a1e0::/48`), or MagicDNS `.ts.net` host.
pub fn is_tailscale_endpoint(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let h = host
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if h.ends_with(".ts.net") {
        return true;
    }
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            let [a, b, _, _] = v4.octets();
            a == 100 && (b & 0xC0) == 64
        }
        Ok(IpAddr::V6(v6)) => {
            let seg = v6.segments();
            seg[0] == 0xfd7a && seg[1] == 0x115c && seg[2] == 0xa1e0
        }
        Err(_) => false,
    }
}

/// Alias for [`is_tailscale_endpoint`].
pub fn is_tailscale_url(url: &str) -> bool {
    is_tailscale_endpoint(url)
}

/// Classifies an endpoint URL into its network transport kind.
pub fn classify_endpoint_kind(url: &str) -> EndpointKind {
    if is_loopback_host(url) {
        return EndpointKind::Loopback;
    }
    let Ok(parsed) = url::Url::parse(url) else {
        return EndpointKind::Other;
    };
    let Some(host) = parsed.host_str() else {
        return EndpointKind::Other;
    };
    let h = host
        .trim_matches(|c| c == '[' || c == ']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if h.ends_with(".ts.net") {
        return EndpointKind::TailscaleDns;
    }
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            let [a, b, _, _] = v4.octets();
            if a == 100 && (b & 0xC0) == 64 {
                EndpointKind::TailscaleIp
            } else if v4.is_private() || v4.is_link_local() {
                EndpointKind::Lan
            } else {
                EndpointKind::Other
            }
        }
        Ok(IpAddr::V6(v6)) => {
            let seg = v6.segments();
            if seg[0] == 0xfd7a && seg[1] == 0x115c && seg[2] == 0xa1e0 {
                EndpointKind::TailscaleIp
            } else if (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 {
                EndpointKind::Lan
            } else {
                EndpointKind::Other
            }
        }
        Err(_) => EndpointKind::Other,
    }
}

/// Normalizes, deduplicates, and stably prioritizes endpoints:
/// `Lan` (0), `TailscaleDns` (1), `TailscaleIp` (2), `Other` (3), `Loopback` (4).
pub fn prioritize_endpoints(urls: &[String]) -> Vec<String> {
    let mut normalized = Vec::with_capacity(urls.len());
    let mut seen = HashSet::new();
    for raw in urls {
        if let Ok(norm) = normalize_http_server_url(raw) {
            if seen.insert(norm.clone()) {
                normalized.push(norm);
            }
        }
    }
    normalized.sort_by_key(|u| match classify_endpoint_kind(u) {
        EndpointKind::Lan => 0u8,
        EndpointKind::TailscaleDns => 1u8,
        EndpointKind::TailscaleIp => 2u8,
        EndpointKind::Other => 3u8,
        EndpointKind::Loopback => 4u8,
    });
    normalized
}

/// Returns `true` when `url` targets a private RFC1918 or link-local LAN IPv4 address
/// (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `169.254.0.0/16`).
/// Tailscale `100.64.0.0/10` addresses return `false`.
pub fn is_rfc1918_lan_endpoint(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let h = host.trim_matches(|c| c == '[' || c == ']');
    match h.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_private() || v4.is_link_local(),
        _ => false,
    }
}

/// Orders candidate endpoints according to network context while preserving relative order
/// inside each priority tier.
///
/// When `prefer_tailscale_or_wan` is `true` (e.g. cellular), Tailscale (`100.64.0.0/10` / `.ts.net`)
/// and public/WAN endpoints are placed ahead of RFC1918 LAN endpoints (`192.168.x.x`, `10.x.x.x`).
pub fn order_endpoints_for_network(
    endpoints: &[String],
    prefer_tailscale_or_wan: bool,
) -> Vec<String> {
    let mut normalized = Vec::with_capacity(endpoints.len());
    let mut seen = HashSet::new();
    for raw in endpoints {
        if let Ok(norm) = normalize_http_server_url(raw) {
            if seen.insert(norm.clone()) {
                normalized.push(norm);
            }
        }
    }
    if !prefer_tailscale_or_wan {
        return normalized;
    }
    normalized.sort_by_key(|u| match classify_endpoint_kind(u) {
        EndpointKind::TailscaleDns => 0u8,
        EndpointKind::TailscaleIp => 1u8,
        EndpointKind::Other => 2u8,
        EndpointKind::Lan => 3u8,
        EndpointKind::Loopback => 4u8,
    });
    normalized
}

/// Probes `GET /api/v1/health` and verifies the server identifies as healthy Harmonia.
pub async fn verify_server_health(
    client: &reqwest::Client,
    raw_url: &str,
) -> Result<(String, ServerHealth), SharedError> {
    let normalized = normalize_http_server_url(raw_url)
        .map_err(|e| SharedError::InvalidResponse(e.to_string()))?;
    let url = format!("{}/api/v1/health", normalized);
    let res = client
        .get(&url)
        .timeout(HEALTH_PROBE_TIMEOUT)
        .send()
        .await?;
    let status = res.status();
    if !status.is_success() {
        let msg = res.text().await.unwrap_or_default();
        return Err(SharedError::Http {
            status: status.as_u16(),
            message: msg,
        });
    }
    let health: ServerHealth = res.json().await?;
    if health.status.trim() != "ok" {
        return Err(SharedError::InvalidResponse(format!(
            "unexpected server health status '{}'",
            health.status
        )));
    }
    Ok((normalized, health))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointResolutionError {
    InvalidUrl(ServerUrlError),
    ServerIdentityMismatch {
        expected_id: String,
        actual_id: String,
        actual_name: String,
    },
    Unreachable(String),
}

impl std::fmt::Display for EndpointResolutionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidUrl(e) => write!(f, "{}", e),
            Self::ServerIdentityMismatch {
                expected_id,
                actual_id,
                actual_name,
            } => write!(
                f,
                "server identity mismatch (expected {}, reached '{}' [{}])",
                expected_id, actual_name, actual_id
            ),
            Self::Unreachable(msg) => write!(f, "{}", msg),
        }
    }
}

fn identity_matches(expected_server_id: Option<&str>, health: &ServerHealth) -> bool {
    let Some(exp) = expected_server_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    if health.server_id.trim().is_empty() {
        // Legacy pre-v3 server without server_id cannot assert a different identity,
        // so allow fallback only when caller explicitly targets an explicit endpoint.
        return false;
    }
    health.server_id.trim() == exp
}

fn is_loopback_host(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let h = host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") || h == "0.0.0.0" || h == "::" {
        return true;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return ip.is_loopback() || ip.is_unspecified();
    }
    false
}

/// Discovers Harmonia servers on the LAN via UDP broadcast/loopback probe and validates
/// every candidate with `GET /api/v1/health`.
pub async fn discover_lan_servers(
    timeout: Duration,
    udp_port: u16,
    extra_candidates: &[String],
) -> Vec<DiscoveredServer> {
    let port = if udp_port == 0 {
        DISCOVERY_DEFAULT_PORT
    } else {
        udp_port
    };
    let mut candidate_urls: Vec<String> = Vec::new();
    let mut seen_urls = HashSet::new();

    if let Ok(sock) = UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))).await {
        let _ = sock.set_broadcast(true);
        let broadcast_target = SocketAddr::from((Ipv4Addr::BROADCAST, port));
        let local_target = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let _ = sock.send_to(DISCOVERY_PROBE_MAGIC, broadcast_target).await;
        let _ = sock.send_to(DISCOVERY_PROBE_MAGIC, local_target).await;

        let deadline = Instant::now() + timeout;
        let mut resent = false;
        let mut buf = vec![0u8; 4096];

        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            if !resent && now + Duration::from_millis(250) <= deadline {
                let remaining = deadline.saturating_duration_since(now);
                let slice = remaining.min(Duration::from_millis(220));
                match tokio::time::timeout(slice, sock.recv_from(&mut buf)).await {
                    Ok(Ok((len, src))) => {
                        collect_beacon_urls(&buf[..len], src, &mut candidate_urls, &mut seen_urls);
                    }
                    Ok(Err(_)) => break,
                    Err(_) => {
                        resent = true;
                        let _ = sock.send_to(DISCOVERY_PROBE_MAGIC, broadcast_target).await;
                        let _ = sock.send_to(DISCOVERY_PROBE_MAGIC, local_target).await;
                    }
                }
            } else {
                let remaining = deadline.saturating_duration_since(now);
                match tokio::time::timeout(remaining, sock.recv_from(&mut buf)).await {
                    Ok(Ok((len, src))) => {
                        collect_beacon_urls(&buf[..len], src, &mut candidate_urls, &mut seen_urls);
                    }
                    Ok(Err(_)) | Err(_) => break,
                }
            }
        }
    }

    for extra in extra_candidates {
        if let Ok(norm) = normalize_http_server_url(extra) {
            if seen_urls.insert(norm.clone()) {
                candidate_urls.push(norm);
            }
        }
    }

    if candidate_urls.is_empty() {
        return Vec::new();
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1600))
        .build()
        .unwrap_or_default();

    let mut handles = Vec::with_capacity(candidate_urls.len());
    for url in candidate_urls {
        let c = client.clone();
        handles.push(tokio::spawn(async move {
            verify_server_health(&c, &url).await.ok()
        }));
    }

    let mut grouped: BTreeMap<String, DiscoveredServer> = BTreeMap::new();
    for h in handles {
        if let Ok(Some((url, health))) = h.await {
            let key = if !health.server_id.trim().is_empty() {
                health.server_id.clone()
            } else {
                url.clone()
            };
            grouped
                .entry(key)
                .and_modify(|srv| {
                    if !srv.endpoints.contains(&url) {
                        srv.endpoints.push(url.clone());
                    }
                    // Prefer non-loopback endpoint as primary when available
                    if is_loopback_host(&srv.primary_url) && !is_loopback_host(&url) {
                        srv.primary_url = url.clone();
                    }
                })
                .or_insert_with(|| DiscoveredServer {
                    server_id: health.server_id.clone(),
                    server_name: if health.server_name.trim().is_empty() {
                        "Harmonia Server".to_string()
                    } else {
                        health.server_name.clone()
                    },
                    primary_url: url.clone(),
                    endpoints: vec![url],
                    pairing_v3: health.pairing_v3,
                });
        }
    }

    for srv in grouped.values_mut() {
        srv.endpoints = prioritize_endpoints(&srv.endpoints);
        if let Some(best) = srv
            .endpoints
            .iter()
            .find(|u| !is_loopback_host(u))
            .or_else(|| srv.endpoints.first())
        {
            srv.primary_url = best.clone();
        }
    }

    grouped.into_values().collect()
}

fn collect_beacon_urls(
    bytes: &[u8],
    src: SocketAddr,
    out: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    let Ok(beacon) = serde_json::from_slice::<DiscoveryBeacon>(bytes) else {
        return;
    };
    if beacon.service != "harmonia" || beacon.http_port == 0 {
        return;
    }

    let src_url = match src.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => {
            Some(format!("http://{}:{}", ip, beacon.http_port))
        }
        IpAddr::V6(ip) if !ip.is_unspecified() => {
            Some(format!("http://[{}]:{}", ip, beacon.http_port))
        }
        _ => None,
    };

    for raw in src_url.into_iter().chain(beacon.urls.into_iter()) {
        if let Ok(norm) = normalize_http_server_url(&raw) {
            // Skip unusable 0.0.0.0/:: wildcard URLs and skip loopback URLs advertised by a remote host.
            let parsed = url::Url::parse(&norm).ok();
            let host = parsed
                .as_ref()
                .and_then(|u| u.host_str())
                .unwrap_or_default();
            if host == "0.0.0.0" || host == "::" || host == "[::]" {
                continue;
            }
            if !src.ip().is_loopback() && is_loopback_host(&norm) {
                continue;
            }
            if seen.insert(norm.clone()) {
                out.push(norm);
            }
        }
    }
}

/// Resolves a reachable Harmonia endpoint matching `expected_server_id` (if set),
/// failing cleanly on identity mismatch instead of leaking tokens to another server.
pub async fn resolve_server_endpoint(
    client: &reqwest::Client,
    expected_server_id: Option<&str>,
    primary_url: &str,
    known_endpoints: &[String],
    try_discovery: bool,
    discovery_port: u16,
) -> Result<(String, ServerHealth, Vec<String>), EndpointResolutionError> {
    resolve_server_endpoint_for_network(
        client,
        expected_server_id,
        primary_url,
        known_endpoints,
        false,
        try_discovery,
        discovery_port,
    )
    .await
}

/// Network-aware variant of [`resolve_server_endpoint`].
///
/// When `prefer_tailscale_or_wan` is `true` (cellular), Tailscale (`100.64.0.0/10`) and WAN
/// endpoints are prioritized ahead of RFC1918 LAN addresses. Multiple candidates are probed
/// concurrently so an unresponsive LAN address never stalls failover to a reachable endpoint.
pub async fn resolve_server_endpoint_for_network(
    client: &reqwest::Client,
    expected_server_id: Option<&str>,
    primary_url: &str,
    known_endpoints: &[String],
    prefer_tailscale_or_wan: bool,
    try_discovery: bool,
    discovery_port: u16,
) -> Result<(String, ServerHealth, Vec<String>), EndpointResolutionError> {
    let raw_candidates = merge_endpoints(primary_url, known_endpoints, &[]);
    let candidates = order_endpoints_for_network(&raw_candidates, prefer_tailscale_or_wan);
    if candidates.is_empty() && !try_discovery {
        return Err(EndpointResolutionError::InvalidUrl(ServerUrlError::Empty));
    }

    let mut mismatch: Option<EndpointResolutionError> = None;
    let mut last_err: Option<String> = None;
    let has_expected_id = expected_server_id
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);

    if candidates.len() == 1 {
        match verify_server_health(client, &candidates[0]).await {
            Ok((norm_url, health)) => {
                if has_expected_id {
                    if identity_matches(expected_server_id, &health) {
                        let merged = merge_endpoints(&norm_url, &candidates, &[]);
                        return Ok((norm_url, health, merged));
                    } else {
                        let actual_id = if health.server_id.trim().is_empty() {
                            "<missing>".to_string()
                        } else {
                            health.server_id
                        };
                        mismatch = Some(EndpointResolutionError::ServerIdentityMismatch {
                            expected_id: expected_server_id.unwrap_or_default().to_string(),
                            actual_id,
                            actual_name: health.server_name,
                        });
                    }
                } else {
                    let merged = merge_endpoints(&norm_url, &candidates, &[]);
                    return Ok((norm_url, health, merged));
                }
            }
            Err(e) => {
                last_err = Some(e.to_string());
            }
        }
    } else if candidates.len() > 1 {
        let lan_flags: Vec<bool> = candidates
            .iter()
            .map(|u| classify_endpoint_kind(u) == EndpointKind::Lan)
            .collect();
        let mut remaining_lan_probes: usize = lan_flags.iter().filter(|&&b| b).count();
        let use_lan_preference = !prefer_tailscale_or_wan
            && remaining_lan_probes > 0
            && remaining_lan_probes < candidates.len();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(
            usize,
            Result<(String, ServerHealth), SharedError>,
        )>();
        let mut handles = Vec::with_capacity(candidates.len());
        for (idx, url) in candidates.iter().enumerate() {
            let c = client.clone();
            let u = url.clone();
            let tx_c = tx.clone();
            handles.push(tokio::spawn(async move {
                let res = verify_server_health(&c, &u).await;
                let _ = tx_c.send((idx, res));
            }));
        }
        drop(tx);

        let mut pending_non_lan: Option<(String, ServerHealth)> = None;
        let mut lan_deadline: Option<tokio::time::Instant> = None;

        loop {
            let received = if let Some(deadline) = lan_deadline {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(opt) => opt,
                    Err(_) => {
                        if let Some((norm_url, health)) = pending_non_lan.take() {
                            for h in &handles {
                                h.abort();
                            }
                            let merged = merge_endpoints(&norm_url, &candidates, &[]);
                            return Ok((norm_url, health, merged));
                        }
                        break;
                    }
                }
            } else {
                rx.recv().await
            };

            let Some((idx, res)) = received else {
                if let Some((norm_url, health)) = pending_non_lan.take() {
                    let merged = merge_endpoints(&norm_url, &candidates, &[]);
                    return Ok((norm_url, health, merged));
                }
                break;
            };

            let is_lan = lan_flags.get(idx).copied().unwrap_or(false);
            if is_lan {
                remaining_lan_probes = remaining_lan_probes.saturating_sub(1);
            }

            match res {
                Ok((norm_url, health)) => {
                    let matches_id =
                        !has_expected_id || identity_matches(expected_server_id, &health);
                    if matches_id {
                        if use_lan_preference && !is_lan && remaining_lan_probes > 0 {
                            if pending_non_lan.is_none() {
                                pending_non_lan = Some((norm_url, health));
                                lan_deadline =
                                    Some(tokio::time::Instant::now() + Duration::from_millis(200));
                            }
                        } else {
                            for h in &handles {
                                h.abort();
                            }
                            let merged = merge_endpoints(&norm_url, &candidates, &[]);
                            return Ok((norm_url, health, merged));
                        }
                    } else {
                        let actual_id = if health.server_id.trim().is_empty() {
                            "<missing>".to_string()
                        } else {
                            health.server_id
                        };
                        mismatch = Some(EndpointResolutionError::ServerIdentityMismatch {
                            expected_id: expected_server_id.unwrap_or_default().to_string(),
                            actual_id,
                            actual_name: health.server_name,
                        });
                    }
                }
                Err(e) => {
                    last_err = Some(e.to_string());
                }
            }

            if pending_non_lan.is_some() && remaining_lan_probes == 0 {
                if let Some((norm_url, health)) = pending_non_lan.take() {
                    for h in &handles {
                        h.abort();
                    }
                    let merged = merge_endpoints(&norm_url, &candidates, &[]);
                    return Ok((norm_url, health, merged));
                }
            }
        }
    }

    if try_discovery {
        let discovered =
            discover_lan_servers(Duration::from_millis(750), discovery_port, &[]).await;
        for srv in discovered {
            if let Some(exp) = expected_server_id.map(str::trim).filter(|s| !s.is_empty()) {
                if srv.server_id != exp {
                    continue;
                }
            }
            if let Ok((norm_url, health)) = verify_server_health(client, &srv.primary_url).await {
                if identity_matches(expected_server_id, &health)
                    || expected_server_id
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true)
                {
                    let merged = merge_endpoints(&norm_url, &candidates, &srv.endpoints);
                    return Ok((norm_url, health, merged));
                }
            }
        }
    }

    if let Some(err) = mismatch {
        return Err(err);
    }

    Err(EndpointResolutionError::Unreachable(
        last_err.unwrap_or_else(|| "no reachable Harmonia server endpoint".into()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_http_server_url_handles_bare_ips_and_blocks_tls() {
        assert_eq!(
            normalize_http_server_url("100.78.60.25:8083/").unwrap(),
            "http://100.78.60.25:8083"
        );
        assert_eq!(
            normalize_http_server_url("192.168.1.50").unwrap(),
            "http://192.168.1.50:8083"
        );
        assert_eq!(
            normalize_http_server_url("http://192.168.1.50:9090/").unwrap(),
            "http://192.168.1.50:9090"
        );
        assert_eq!(
            normalize_http_server_url("https://100.78.60.25:8083"),
            Err(ServerUrlError::UnsupportedTls)
        );
        assert_eq!(
            normalize_http_server_url("wss://100.78.60.25:8083"),
            Err(ServerUrlError::UnsupportedTls)
        );
        assert_eq!(normalize_http_server_url("   "), Err(ServerUrlError::Empty));
    }

    #[test]
    fn merge_endpoints_deduplicates_preserving_priority() {
        let merged = merge_endpoints(
            "100.78.60.25:8083",
            &[
                "http://192.168.1.10:8083/".into(),
                "http://100.78.60.25:8083".into(),
            ],
            &[
                "http://192.168.1.10:8083".into(),
                "https://bad.local".into(),
            ],
        );
        assert_eq!(
            merged,
            vec![
                "http://100.78.60.25:8083".to_string(),
                "http://192.168.1.10:8083".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn discover_and_resolve_endpoints_preserve_identity_and_block_mismatch() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn spawn_health_server(
            server_id: &'static str,
            name: &'static str,
        ) -> (String, tokio::task::JoinHandle<()>) {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let body = serde_json::json!({
                        "status": "ok",
                        "server_id": server_id,
                        "server_name": name,
                        "version": "0.1.0",
                        "pairing_v3": true
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                }
            });
            (format!("http://127.0.0.1:{}", port), handle)
        }

        let (url_a, h_a) = spawn_health_server("srv-id-A", "Home Studio").await;
        let (url_b, h_b) = spawn_health_server("srv-id-B", "Rogue Server").await;

        let port_a = url::Url::parse(&url_a).unwrap().port().unwrap();
        let udp_srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let udp_port = udp_srv.local_addr().unwrap().port();
        let beacon_payload = serde_json::to_vec(&DiscoveryBeacon {
            service: "harmonia".into(),
            protocol_version: 3,
            server_id: "srv-id-A".into(),
            server_name: "Home Studio".into(),
            http_port: port_a,
            urls: vec![url_a.clone()],
        })
        .unwrap();
        let h_udp = tokio::spawn(async move {
            let mut buf = [0u8; 256];
            for _ in 0..4 {
                if let Ok((len, peer)) = udp_srv.recv_from(&mut buf).await {
                    if &buf[..len] == DISCOVERY_PROBE_MAGIC {
                        let _ = udp_srv.send_to(&beacon_payload, peer).await;
                    }
                }
            }
        });

        let found = discover_lan_servers(Duration::from_millis(600), udp_port, &[]).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].server_id, "srv-id-A");
        assert_eq!(found[0].primary_url, url_a);

        // Endpoint failover picks secondary endpoint for matching server_id
        let client = reqwest::Client::new();
        let (resolved, health, _) = resolve_server_endpoint(
            &client,
            Some("srv-id-A"),
            "http://127.0.0.1:1",
            &[url_a.clone()],
            false,
            0,
        )
        .await
        .unwrap();
        assert_eq!(resolved, url_a);
        assert_eq!(health.server_id, "srv-id-A");

        // Mismatched server_id (including empty/missing server_id) is explicitly rejected
        let mismatch =
            resolve_server_endpoint(&client, Some("srv-id-A"), &url_b, &[], false, 0).await;
        assert!(matches!(
            mismatch,
            Err(EndpointResolutionError::ServerIdentityMismatch { .. })
        ));

        let (url_anon, h_anon) = spawn_health_server("", "Unverified Server").await;
        let anon_mismatch =
            resolve_server_endpoint(&client, Some("srv-id-A"), &url_anon, &[], false, 0).await;
        assert!(matches!(
            anon_mismatch,
            Err(EndpointResolutionError::ServerIdentityMismatch { .. })
        ));

        h_udp.abort();
        h_a.abort();
        h_b.abort();
        h_anon.abort();
    }

    #[test]
    fn order_endpoints_for_network_prioritizes_tailscale_and_wan_on_cellular() {
        let eps = vec![
            "http://192.168.1.50:8083".to_string(),
            "http://10.0.0.12:8083".to_string(),
            "http://music.example.com:8083".to_string(),
            "http://100.78.60.25:8085".to_string(),
            "http://127.0.0.1:8085".to_string(),
        ];

        assert!(is_tailscale_endpoint("http://100.78.60.25:8085"));
        assert!(is_tailscale_endpoint("http://home-pc.tail123.ts.net:8085"));
        assert!(!is_tailscale_endpoint("http://192.168.1.50:8083"));
        assert!(is_rfc1918_lan_endpoint("http://192.168.1.50:8083"));
        assert!(is_rfc1918_lan_endpoint("http://10.0.0.12:8083"));
        assert!(!is_rfc1918_lan_endpoint("http://100.78.60.25:8085"));

        // Wi-Fi preserves original order
        assert_eq!(order_endpoints_for_network(&eps, false), eps);

        // Cellular places Tailscale first, then public/WAN, then RFC1918 LAN, then loopback
        assert_eq!(
            order_endpoints_for_network(&eps, true),
            vec![
                "http://100.78.60.25:8085".to_string(),
                "http://music.example.com:8083".to_string(),
                "http://192.168.1.50:8083".to_string(),
                "http://10.0.0.12:8083".to_string(),
                "http://127.0.0.1:8085".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn resolve_server_endpoint_for_network_does_not_stall_on_unresponsive_primary() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        // Black-hole server: accepts TCP and never responds (simulates dead LAN IP on cellular)
        let stalled_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stalled_port = stalled_listener.local_addr().unwrap().port();
        let h_stalled = tokio::spawn(async move {
            if let Ok((_sock, _)) = stalled_listener.accept().await {
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        });

        // Healthy reachable endpoint
        let ok_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ok_port = ok_listener.local_addr().unwrap().port();
        let h_ok = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = ok_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let body = serde_json::json!({
                    "status": "ok",
                    "server_id": "srv-fast",
                    "server_name": "Tailscale Server",
                    "version": "0.1.0",
                    "pairing_v3": true
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let stalled_url = format!("http://127.0.0.1:{}", stalled_port);
        let ok_url = format!("http://127.0.0.1:{}", ok_port);
        let client = reqwest::Client::new();
        let started = Instant::now();
        let (resolved, health, merged) = resolve_server_endpoint_for_network(
            &client,
            Some("srv-fast"),
            &stalled_url,
            &[ok_url.clone()],
            true,
            false,
            0,
        )
        .await
        .unwrap();

        assert_eq!(resolved, ok_url);
        assert_eq!(health.server_id, "srv-fast");
        assert_eq!(merged[0], ok_url);
        assert!(merged.contains(&stalled_url));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "parallel probing should not stall on dead primary endpoint"
        );

        h_stalled.abort();
        h_ok.abort();
    }

    #[test]
    fn normalize_magic_dns_trailing_dot_and_short_name() {
        assert_eq!(
            normalize_http_server_url("uwupc.tail738802.ts.net.").unwrap(),
            "http://uwupc.tail738802.ts.net:8083"
        );
        assert_eq!(
            normalize_http_server_url("http://uwupc.tail738802.ts.net.:8085").unwrap(),
            "http://uwupc.tail738802.ts.net:8085"
        );
        assert_eq!(
            normalize_http_server_url("uwupc").unwrap(),
            "http://uwupc:8083"
        );
        assert_eq!(
            normalize_http_server_url("http://uwupc.tail738802.ts.net.:8085/").unwrap(),
            "http://uwupc.tail738802.ts.net:8085"
        );
        assert!(is_tailscale_endpoint(
            "http://uwupc.tail738802.ts.net.:8085"
        ));
        assert!(is_tailscale_url("http://uwupc.tail738802.ts.net.:8085"));
        assert!(is_tailscale_url("http://100.78.60.25:8085"));
        assert!(!is_tailscale_url("http://192.168.1.50:8083"));
    }

    #[test]
    fn classify_and_prioritize_endpoints() {
        assert_eq!(
            classify_endpoint_kind("http://192.168.1.50:8083"),
            EndpointKind::Lan
        );
        assert_eq!(
            classify_endpoint_kind("http://10.0.0.12:8083"),
            EndpointKind::Lan
        );
        assert_eq!(
            classify_endpoint_kind("http://uwupc.tail738802.ts.net.:8083"),
            EndpointKind::TailscaleDns
        );
        assert_eq!(
            classify_endpoint_kind("http://100.78.60.25:8083"),
            EndpointKind::TailscaleIp
        );
        assert_eq!(
            classify_endpoint_kind("http://[fd7a:115c:a1e0::1]:8083"),
            EndpointKind::TailscaleIp
        );
        assert_eq!(
            classify_endpoint_kind("http://127.0.0.1:8083"),
            EndpointKind::Loopback
        );
        assert_eq!(
            classify_endpoint_kind("http://music.example.com:8083"),
            EndpointKind::Other
        );

        let raw = vec![
            "http://127.0.0.1:8083".to_string(),
            "http://music.example.com:8083".to_string(),
            "http://100.78.60.25:8083".to_string(),
            "http://uwupc.tail738802.ts.net.:8083".to_string(),
            "http://192.168.1.50:8083".to_string(),
            "http://100.78.60.25:8083/".to_string(),
        ];
        assert_eq!(
            prioritize_endpoints(&raw),
            vec![
                "http://192.168.1.50:8083".to_string(),
                "http://uwupc.tail738802.ts.net:8083".to_string(),
                "http://100.78.60.25:8083".to_string(),
                "http://music.example.com:8083".to_string(),
                "http://127.0.0.1:8083".to_string(),
            ]
        );
        assert_eq!(
            order_endpoints_for_network(&raw, true),
            vec![
                "http://uwupc.tail738802.ts.net:8083".to_string(),
                "http://100.78.60.25:8083".to_string(),
                "http://music.example.com:8083".to_string(),
                "http://192.168.1.50:8083".to_string(),
                "http://127.0.0.1:8083".to_string(),
            ]
        );
    }
}
