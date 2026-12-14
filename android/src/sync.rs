use futures_util::{SinkExt, StreamExt};
use harmonia_shared::Event;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

const MAX_DEDUP_IDS: usize = 64;
pub const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const WS_PING_INTERVAL: Duration = Duration::from_secs(20);
pub const WS_PING_SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum SyncMessage {
    Connected { revision: i64 },
    Event(Event),
    Disconnected(String),
}

#[derive(Debug, Default)]
pub struct RevisionTracker {
    last_revision: i64,
    recent_keys: VecDeque<String>,
}

impl RevisionTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_revision(&self) -> i64 {
        self.last_revision
    }

    pub fn set_revision(&mut self, rev: i64) {
        if rev > self.last_revision {
            self.last_revision = rev;
        }
    }

    /// Returns `true` if this event advances library revision or carries a novel
    /// key so duplicate WebSocket replays do not trigger redundant full reloads.
    pub fn should_apply(&mut self, ev: &Event) -> bool {
        if ev.revision > 0 && ev.revision <= self.last_revision {
            return false;
        }
        let key = format!("{}|{}|{}", ev.r#type, ev.revision, ev.timestamp);
        if self.recent_keys.iter().any(|k| k == &key) {
            return false;
        }
        if self.recent_keys.len() >= MAX_DEDUP_IDS {
            self.recent_keys.pop_front();
        }
        self.recent_keys.push_back(key);
        if ev.revision > self.last_revision {
            self.last_revision = ev.revision;
        }
        true
    }
}

/// Validates and constructs an authenticated WebSocket upgrade request using
/// `Authorization: Bearer <token>` headers only (never query params).
///
/// Enforces plain HTTP/WS policy: rejects `https://` and `wss://` until TLS certificate
/// verification and Android root store initialization are implemented.
pub fn build_ws_request(
    base_url: &str,
    token: &str,
) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("server_url is empty".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("wss://") {
        return Err(
            "HTTPS/WSS is not supported without verified TLS configuration; use plain http://"
                .into(),
        );
    }
    let parsed = Url::parse(trimmed).map_err(|e| e.to_string())?;
    if parsed.scheme() != "http" || parsed.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err("server_url must start with http://".into());
    }
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("HTTP://"))
        .unwrap_or_else(|| &trimmed["http://".len()..]);
    let full = format!("ws://{}/api/v1/ws", rest);
    let mut req = full.into_client_request().map_err(|e| e.to_string())?;
    if !token.is_empty() {
        let hv = HeaderValue::from_str(&format!("Bearer {}", token)).map_err(|e| e.to_string())?;
        req.headers_mut().insert("Authorization", hv);
    }
    Ok(req)
}

pub fn backoff_delay_ms(attempt: u32) -> u64 {
    let exp = 1000u64.saturating_mul(1u64 << attempt.min(4));
    exp.min(15_000)
}

/// Owned handle to a single WebSocket synchronization session and its message consumer,
/// guaranteeing clean instantaneous shutdown on disconnect, credential change, or drop.
#[derive(Default)]
pub struct WsSyncHandle {
    cancel_tx: Option<watch::Sender<bool>>,
    loop_handle: Option<JoinHandle<()>>,
    consumer_handle: Option<JoinHandle<()>>,
}

impl WsSyncHandle {
    pub fn stop(&mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(true);
        }
        if let Some(handle) = self.loop_handle.take() {
            handle.abort();
        }
        if let Some(handle) = self.consumer_handle.take() {
            handle.abort();
        }
    }

    pub fn is_running(&self) -> bool {
        self.loop_handle
            .as_ref()
            .map(|h| !h.is_finished())
            .unwrap_or(false)
    }

    pub fn restart<F>(
        &mut self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        active_flag: Arc<AtomicBool>,
        foreground_flag: Arc<AtomicBool>,
        mut on_msg: F,
    ) -> Result<(), String>
    where
        F: FnMut(SyncMessage) + Send + 'static,
    {
        self.stop();
        // Validate URL scheme upfront before launching any reconnect loop.
        let _ = build_ws_request(&base_url, &token)?;

        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (tx, mut rx) = mpsc::unbounded_channel::<SyncMessage>();
        let loop_handle = spawn_sync_loop_with_cancel(
            runtime,
            base_url,
            token,
            active_flag,
            foreground_flag,
            cancel_rx,
            tx,
        );

        let mut consumer_cancel = cancel_tx.subscribe();
        let consumer_handle = runtime.spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = consumer_cancel.changed() => {
                        if *consumer_cancel.borrow() {
                            break;
                        }
                    }
                    msg_opt = rx.recv() => {
                        let Some(msg) = msg_opt else { break };
                        on_msg(msg);
                    }
                }
            }
        });

        self.cancel_tx = Some(cancel_tx);
        self.loop_handle = Some(loop_handle);
        self.consumer_handle = Some(consumer_handle);
        Ok(())
    }
}

impl Drop for WsSyncHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Long-lived WebSocket reconnect loop authenticating via `Authorization: Bearer` header
/// (never putting bearer credentials in the URL). Suspends cleanly when `foreground` is false,
/// sends periodic WebSocket keepalive pings, reconnects on stale/half-open connections, and
/// exits immediately on `cancel_rx`.
pub fn spawn_sync_loop_with_cancel(
    runtime: &tokio::runtime::Handle,
    base_url: String,
    token: String,
    active_flag: Arc<AtomicBool>,
    foreground_flag: Arc<AtomicBool>,
    cancel_rx: watch::Receiver<bool>,
    tx: mpsc::UnboundedSender<SyncMessage>,
) -> JoinHandle<()> {
    spawn_sync_loop_with_timeouts(
        runtime,
        base_url,
        token,
        active_flag,
        foreground_flag,
        cancel_rx,
        tx,
        WS_CONNECT_TIMEOUT,
        WS_PING_INTERVAL,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_sync_loop_with_timeouts(
    runtime: &tokio::runtime::Handle,
    base_url: String,
    token: String,
    active_flag: Arc<AtomicBool>,
    foreground_flag: Arc<AtomicBool>,
    mut cancel_rx: watch::Receiver<bool>,
    tx: mpsc::UnboundedSender<SyncMessage>,
    connect_timeout: Duration,
    ping_interval: Duration,
) -> JoinHandle<()> {
    runtime.spawn(async move {
        let mut attempt = 0u32;
        while active_flag.load(Ordering::SeqCst) && !*cancel_rx.borrow() {
            if !foreground_flag.load(Ordering::SeqCst) {
                tokio::select! {
                    biased;
                    _ = cancel_rx.changed() => {
                        if *cancel_rx.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_millis(400)) => {}
                }
                continue;
            }

            let req = match build_ws_request(&base_url, &token) {
                Ok(r) => r,
                Err(e) => {
                    let _ = tx.send(SyncMessage::Disconnected(e));
                    break;
                }
            };

            let connect_res = tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        break;
                    }
                    continue;
                }
                res = tokio::time::timeout(connect_timeout, tokio_tungstenite::connect_async(req)) => res,
            };

            match connect_res {
                Ok(Ok((ws_stream, _))) => {
                    attempt = 0;
                    let (mut write, mut read) = ws_stream.split();
                    let mut awaiting_pong = false;
                    while active_flag.load(Ordering::SeqCst)
                        && foreground_flag.load(Ordering::SeqCst)
                        && !*cancel_rx.borrow()
                    {
                        tokio::select! {
                            biased;
                            _ = cancel_rx.changed() => {
                                if *cancel_rx.borrow() {
                                    return;
                                }
                            }
                            frame = tokio::time::timeout(ping_interval, read.next()) => {
                                match frame {
                                    Ok(Some(Ok(msg))) => {
                                        awaiting_pong = false;
                                        match msg {
                                            Message::Text(txt) => {
                                                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
                                                    if v.get("type").and_then(|t| t.as_str()) == Some("hello") {
                                                        let rev = v
                                                            .get("revision")
                                                            .and_then(|r| r.as_i64())
                                                            .unwrap_or(0);
                                                        let _ = tx.send(SyncMessage::Connected { revision: rev });
                                                        continue;
                                                    }
                                                }
                                                if let Ok(ev) = serde_json::from_str::<Event>(&txt) {
                                                    let _ = tx.send(SyncMessage::Event(ev));
                                                }
                                            }
                                            Message::Ping(payload) => {
                                                let _ = tokio::time::timeout(
                                                    WS_PING_SEND_TIMEOUT,
                                                    write.send(Message::Pong(payload)),
                                                )
                                                .await;
                                            }
                                            Message::Pong(_) => {}
                                            Message::Close(_) => {
                                                let _ = tx.send(SyncMessage::Disconnected("stream closed".into()));
                                                break;
                                            }
                                            _ => {}
                                        }
                                    }
                                    Ok(Some(Err(e))) => {
                                        let _ = tx.send(SyncMessage::Disconnected(e.to_string()));
                                        break;
                                    }
                                    Ok(None) => {
                                        let _ = tx.send(SyncMessage::Disconnected("stream closed".into()));
                                        break;
                                    }
                                    Err(_) => {
                                        if awaiting_pong {
                                            let _ = tx.send(SyncMessage::Disconnected("keepalive ping timeout".into()));
                                            break;
                                        }
                                        let send_res = tokio::time::timeout(
                                            WS_PING_SEND_TIMEOUT,
                                            write.send(Message::Ping(Default::default())),
                                        )
                                        .await;
                                        match send_res {
                                            Ok(Ok(())) => {
                                                awaiting_pong = true;
                                            }
                                            Ok(Err(e)) => {
                                                let _ = tx.send(SyncMessage::Disconnected(format!("keepalive ping failed: {e}")));
                                                break;
                                            }
                                            Err(_) => {
                                                let _ = tx.send(SyncMessage::Disconnected("keepalive ping send timeout".into()));
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(Err(e)) => {
                    let msg = e.to_string();
                    let unauthorized = msg.contains("401") || msg.contains("403");
                    let _ = tx.send(SyncMessage::Disconnected(if unauthorized {
                        "unauthorized".into()
                    } else {
                        msg
                    }));
                    if unauthorized {
                        break;
                    }
                }
                Err(_) => {
                    let _ = tx.send(SyncMessage::Disconnected("connect timeout".into()));
                }
            }

            if !active_flag.load(Ordering::SeqCst) || *cancel_rx.borrow() {
                break;
            }
            let wait_ms = backoff_delay_ms(attempt);
            attempt = attempt.saturating_add(1);
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn stale_silent_ws_triggers_ping_timeout_and_reconnects() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let connections = Arc::new(AtomicUsize::new(0));
        let conns_srv = connections.clone();

        let srv = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let conn_num = conns_srv.fetch_add(1, Ordering::SeqCst) + 1;
                tokio::spawn(async move {
                    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                        return;
                    };
                    let hello = serde_json::json!({
                        "type": "hello",
                        "revision": conn_num as i64
                    })
                    .to_string();
                    let _ = ws.send(Message::Text(hello.into())).await;
                    if conn_num == 1 {
                        // Simulate a half-open cellular TCP socket: never read or reply to pings.
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    } else {
                        while let Some(Ok(msg)) = ws.next().await {
                            if let Message::Ping(p) = msg {
                                let _ = ws.send(Message::Pong(p)).await;
                            }
                        }
                    }
                });
            }
        });

        let active = Arc::new(AtomicBool::new(true));
        let fg = Arc::new(AtomicBool::new(true));
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (tx, mut rx) = mpsc::unbounded_channel();

        let loop_h = spawn_sync_loop_with_timeouts(
            &tokio::runtime::Handle::current(),
            format!("http://{}", addr),
            "tok".into(),
            active.clone(),
            fg.clone(),
            cancel_rx,
            tx,
            Duration::from_secs(2),
            Duration::from_millis(120),
        );

        let mut saw_connected_1 = false;
        let mut saw_ping_timeout = false;
        let mut saw_connected_2 = false;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
                Ok(Some(SyncMessage::Connected { revision: 1 })) => saw_connected_1 = true,
                Ok(Some(SyncMessage::Disconnected(reason)))
                    if reason.contains("keepalive ping timeout") =>
                {
                    saw_ping_timeout = true;
                }
                Ok(Some(SyncMessage::Connected { revision: 2 })) => {
                    saw_connected_2 = true;
                    break;
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => {}
            }
        }

        let _ = cancel_tx.send(true);
        loop_h.abort();
        srv.abort();

        assert!(saw_connected_1, "expected initial WS connect");
        assert!(
            saw_ping_timeout,
            "expected keepalive ping timeout on half-open WS"
        );
        assert!(
            saw_connected_2,
            "expected automatic WS reconnect after keepalive ping timeout"
        );
    }
}
