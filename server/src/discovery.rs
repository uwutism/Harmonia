use crate::state::AppState;
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tokio::net::UdpSocket;

pub const DISCOVERY_PROBE_MAGIC: &[u8] = b"HARMONIA_DISCOVER_V3";

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveryBeacon {
    pub service: String,
    pub protocol_version: u32,
    pub server_id: String,
    pub server_name: String,
    pub http_port: u16,
    pub urls: Vec<String>,
}

/// Runs one iteration-capable UDP discovery responder on the given socket.
pub async fn serve_discovery_socket(
    sock: UdpSocket,
    state: Arc<AppState>,
    advertised_urls: Vec<String>,
) {
    serve_discovery_socket_inner(sock, state, advertised_urls, None).await;
}

/// Runs the UDP discovery responder until `shutdown_rx` becomes `true`.
pub async fn serve_discovery_socket_with_shutdown(
    sock: UdpSocket,
    state: Arc<AppState>,
    advertised_urls: Vec<String>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) {
    serve_discovery_socket_inner(sock, state, advertised_urls, Some(shutdown_rx)).await;
}

async fn wait_for_shutdown(shutdown_rx: &mut Option<tokio::sync::watch::Receiver<bool>>) {
    match shutdown_rx {
        Some(rx) => loop {
            if *rx.borrow() {
                return;
            }
            if rx.changed().await.is_err() {
                return;
            }
        },
        None => std::future::pending().await,
    }
}

async fn serve_discovery_socket_inner(
    sock: UdpSocket,
    state: Arc<AppState>,
    advertised_urls: Vec<String>,
    mut shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) {
    let (server_id, server_name) = state.server_identity().await;
    let beacon = DiscoveryBeacon {
        service: "harmonia".into(),
        protocol_version: 3,
        server_id,
        server_name,
        http_port: state.config.port,
        urls: advertised_urls,
    };
    let payload = match serde_json::to_vec(&beacon) {
        Ok(b) => b,
        Err(_) => return,
    };

    let mut buf = [0u8; 512];
    loop {
        if shutdown_rx
            .as_ref()
            .map(|rx| *rx.borrow())
            .unwrap_or(false)
        {
            break;
        }
        tokio::select! {
            _ = wait_for_shutdown(&mut shutdown_rx) => {
                tracing::debug!("LAN discovery responder shutting down");
                break;
            }
            res = sock.recv_from(&mut buf) => {
                match res {
                    Ok((len, peer)) => {
                        if &buf[..len] == DISCOVERY_PROBE_MAGIC {
                            let _ = sock.send_to(&payload, peer).await;
                        }
                    }
                    Err(e) => {
                        tracing::warn!("LAN discovery socket error: {}", e);
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    }
                }
            }
        }
    }
}

pub async fn start_discovery_responder(state: Arc<AppState>, advertised_urls: Vec<String>) {
    let _ = start_discovery_responder_inner(state, advertised_urls, None).await;
}

pub async fn start_discovery_responder_with_shutdown(
    state: Arc<AppState>,
    advertised_urls: Vec<String>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Option<tokio::task::JoinHandle<()>> {
    start_discovery_responder_inner(state, advertised_urls, Some(shutdown_rx)).await
}

async fn start_discovery_responder_inner(
    state: Arc<AppState>,
    advertised_urls: Vec<String>,
    shutdown_rx: Option<tokio::sync::watch::Receiver<bool>>,
) -> Option<tokio::task::JoinHandle<()>> {
    let bind_ip = if state.config.host == "127.0.0.1" {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let addr = SocketAddr::from((bind_ip, state.config.discovery_port));
    match UdpSocket::bind(addr).await {
        Ok(sock) => {
            let _ = sock.set_broadcast(true);
            tracing::info!(
                "Harmonia discovery responder listening on udp://{}",
                sock.local_addr()
                    .map(|a| a.to_string())
                    .unwrap_or_else(|_| addr.to_string())
            );
            Some(tokio::spawn(serve_discovery_socket_inner(
                sock,
                state,
                advertised_urls,
                shutdown_rx,
            )))
        }
        Err(e) => {
            tracing::warn!(
                "Could not bind LAN discovery socket on udp://{}: {} (HTTP server unaffected)",
                addr,
                e
            );
            None
        }
    }
}
