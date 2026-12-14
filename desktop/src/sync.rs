use std::collections::{HashMap, VecDeque};

use futures_util::StreamExt;
use harmonia_shared::{search_catalog, Album, Artist, Event, Track};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use url::Url;

const MAX_DEDUP_IDS: usize = 64;
const MAX_BACKOFF_MS: u64 = 15_000;

#[derive(Debug, Clone, PartialEq)]
pub enum SyncMessage {
    Connected { revision: i64 },
    Event(Event),
    Disconnected(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsBuildError {
    EmptyUrl,
    UnsupportedTls,
    InvalidUrl(String),
}

/// Deduplicates WebSocket library synchronization events using monotonically
/// increasing revisions plus a bounded FIFO window of recent event keys.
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

    /// Returns `true` if `ev` introduces a higher revision or unseen event key.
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

/// Builds an authenticated HTTP upgrade request to `/api/v1/ws` using
/// `Authorization: Bearer <token>` headers only (never query parameters).
///
/// Enforces plain HTTP/WS policy: explicitly rejects `https://` and `wss://`
/// without silent downgrade.
pub fn build_ws_request(
    base_url: &str,
    token: &str,
) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, WsBuildError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(WsBuildError::EmptyUrl);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("wss://") {
        return Err(WsBuildError::UnsupportedTls);
    }
    let parsed = Url::parse(trimmed).map_err(|e| WsBuildError::InvalidUrl(e.to_string()))?;
    if parsed.scheme() != "http" || parsed.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err(WsBuildError::InvalidUrl(
            "server_url must start with http://".into(),
        ));
    }

    let ws_base = format!(
        "ws://{}",
        trimmed
            .strip_prefix("http://")
            .or_else(|| trimmed.strip_prefix("HTTP://"))
            .unwrap_or_else(|| &trimmed["http://".len()..])
    );
    let full = format!("{}/api/v1/ws", ws_base);
    let mut req = full
        .into_client_request()
        .map_err(|e| WsBuildError::InvalidUrl(e.to_string()))?;
    if !token.is_empty() {
        let hv = HeaderValue::from_str(&format!("Bearer {}", token))
            .map_err(|e| WsBuildError::InvalidUrl(e.to_string()))?;
        req.headers_mut().insert("Authorization", hv);
    }
    Ok(req)
}

pub fn backoff_delay_ms(attempt: u32) -> u64 {
    let exp = 1000u64.saturating_mul(1u64 << attempt.min(4));
    exp.min(MAX_BACKOFF_MS)
}

pub fn parse_ws_payload(txt: &str) -> Option<SyncMessage> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(txt) {
        if v.get("type").and_then(|t| t.as_str()) == Some("hello") {
            let rev = v.get("revision").and_then(|r| r.as_i64()).unwrap_or(0);
            return Some(SyncMessage::Connected { revision: rev });
        }
    }
    serde_json::from_str::<Event>(txt)
        .ok()
        .map(SyncMessage::Event)
}

/// Manages a single-instance cancellable background WebSocket synchronization task.
#[derive(Default)]
pub struct WsSyncHandle {
    cancel_tx: Option<watch::Sender<bool>>,
    ws_task: Option<JoinHandle<()>>,
    consumer_task: Option<JoinHandle<()>>,
}

impl WsSyncHandle {
    /// Cancels any active WebSocket reconnect loop and waits/cleans handles so
    /// repeated connections never leave duplicate background loops running.
    pub fn stop(&mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(true);
        }
        if let Some(handle) = self.ws_task.take() {
            handle.abort();
        }
        if let Some(handle) = self.consumer_task.take() {
            handle.abort();
        }
    }

    #[cfg(test)]
    pub fn is_running(&self) -> bool {
        self.ws_task
            .as_ref()
            .map(|h| !h.is_finished())
            .unwrap_or(false)
    }

    pub fn restart(
        &mut self,
        runtime: &tokio::runtime::Handle,
        base_url: String,
        token: String,
        on_msg: impl FnMut(SyncMessage) + Send + 'static,
    ) -> Result<(), WsBuildError> {
        self.stop();
        // Validate URL upfront before spawning any reconnect loop.
        let _ = build_ws_request(&base_url, &token)?;

        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (tx, mut rx) = mpsc::unbounded_channel::<SyncMessage>();
        let ws_task = spawn_ws_loop(runtime, base_url, token, cancel_rx, tx);

        let mut on_msg = on_msg;
        let mut consumer_cancel = cancel_tx.subscribe();
        let consumer_task = runtime.spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = consumer_cancel.changed() => {
                        if *consumer_cancel.borrow() {
                            break;
                        }
                    }
                    maybe_msg = rx.recv() => {
                        let Some(msg) = maybe_msg else { break };
                        on_msg(msg);
                    }
                }
            }
        });

        self.cancel_tx = Some(cancel_tx);
        self.ws_task = Some(ws_task);
        self.consumer_task = Some(consumer_task);
        Ok(())
    }
}

impl Drop for WsSyncHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_ws_loop(
    runtime: &tokio::runtime::Handle,
    base_url: String,
    token: String,
    mut cancel_rx: watch::Receiver<bool>,
    tx: mpsc::UnboundedSender<SyncMessage>,
) -> JoinHandle<()> {
    runtime.spawn(async move {
        let mut attempt = 0u32;
        while !*cancel_rx.borrow() {
            let req = match build_ws_request(&base_url, &token) {
                Ok(r) => r,
                Err(WsBuildError::UnsupportedTls) => {
                    let _ = tx.send(SyncMessage::Disconnected("unsupported_tls".into()));
                    break;
                }
                Err(e) => {
                    let _ = tx.send(SyncMessage::Disconnected(format!("{:?}", e)));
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
                res = tokio_tungstenite::connect_async(req) => res,
            };

            match connect_res {
                Ok((ws_stream, _)) => {
                    attempt = 0;
                    let (_write, mut read) = ws_stream.split();
                    loop {
                        tokio::select! {
                            biased;
                            _ = cancel_rx.changed() => {
                                if *cancel_rx.borrow() {
                                    return;
                                }
                            }
                            frame = tokio::time::timeout(
                                std::time::Duration::from_secs(30),
                                read.next(),
                            ) => {
                                match frame {
                                    Ok(Some(Ok(msg))) => {
                                        if let tokio_tungstenite::tungstenite::Message::Text(txt) = msg {
                                            if let Some(parsed) = parse_ws_payload(&txt) {
                                                let _ = tx.send(parsed);
                                            }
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
                                        // Periodic idle wakeup to re-check cancellation cleanly.
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) => {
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
            }

            if *cancel_rx.borrow() {
                break;
            }
            let wait = std::time::Duration::from_millis(backoff_delay_ms(attempt));
            attempt = attempt.saturating_add(1);
            tokio::select! {
                biased;
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(wait) => {}
            }
        }
    })
}

/// Filters cached tracks locally with Unicode-aware lowercase matching (supporting Russian
/// Cyrillic titles, artists, and album names when offline or when server search fails).
pub fn local_search_tracks(
    tracks: &[Track],
    albums: &[Album],
    artist_names: &HashMap<String, String>,
    query: &str,
) -> Vec<Track> {
    let artists: Vec<Artist> = artist_names
        .iter()
        .filter_map(|(id_str, name)| {
            let id = id_str.parse().ok()?;
            Some(Artist {
                id,
                name: name.clone(),
                sort_name: None,
                biography: None,
                image_path: None,
                created_at: String::new(),
                updated_at: String::new(),
            })
        })
        .collect();
    search_catalog(&artists, albums, tracks, query).tracks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_request_uses_bearer_header_and_rejects_tls() {
        let req = build_ws_request("http://100.78.60.25:8083/", "secret-tok").unwrap();
        assert_eq!(req.uri().to_string(), "ws://100.78.60.25:8083/api/v1/ws");
        assert_eq!(
            req.headers()
                .get("Authorization")
                .and_then(|v| v.to_str().ok()),
            Some("Bearer secret-tok")
        );
        assert!(!req.uri().to_string().contains("secret-tok"));

        assert_eq!(
            build_ws_request("https://example.com:8083", "tok").unwrap_err(),
            WsBuildError::UnsupportedTls
        );
        assert_eq!(
            build_ws_request("wss://example.com:8083", "tok").unwrap_err(),
            WsBuildError::UnsupportedTls
        );
    }

    #[test]
    fn hello_parsing_and_revision_dedup_work() {
        assert_eq!(
            parse_ws_payload(r#"{"type":"hello","revision":42}"#),
            Some(SyncMessage::Connected { revision: 42 })
        );

        let mut tracker = RevisionTracker::new();
        tracker.set_revision(10);
        assert_eq!(tracker.last_revision(), 10);

        let stale = Event {
            r#type: "library.updated".into(),
            revision: 10,
            timestamp: "2026-01-01T00:00:00Z".into(),
            data: serde_json::json!({}),
        };
        assert!(!tracker.should_apply(&stale));

        let novel = Event {
            r#type: "library.updated".into(),
            revision: 11,
            timestamp: "2026-01-01T00:00:01Z".into(),
            data: serde_json::json!({}),
        };
        assert!(tracker.should_apply(&novel));
        assert!(!tracker.should_apply(&novel));
        assert_eq!(tracker.last_revision(), 11);
    }

    #[test]
    fn backoff_and_clean_cancellation_work() {
        assert_eq!(backoff_delay_ms(0), 1000);
        assert_eq!(backoff_delay_ms(1), 2000);
        assert_eq!(backoff_delay_ms(2), 4000);
        assert_eq!(backoff_delay_ms(3), 8000);
        assert_eq!(backoff_delay_ms(4), 15_000);
        assert_eq!(backoff_delay_ms(9), 15_000);

        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut handle = WsSyncHandle::default();
        // Start connecting to a closed port (enters reconnect sleep) then immediately restart and stop.
        handle
            .restart(
                rt.handle(),
                "http://127.0.0.1:1".to_string(),
                "tok".to_string(),
                |_| {},
            )
            .unwrap();
        assert!(handle.is_running());

        handle
            .restart(
                rt.handle(),
                "http://127.0.0.1:2".to_string(),
                "tok".to_string(),
                |_| {},
            )
            .unwrap();
        assert!(handle.is_running());

        handle.stop();
        assert!(!handle.is_running());
    }

    #[test]
    fn offline_unicode_cyrillic_search_matches_and_preserves_unicode() {
        let art_id = "11111111-1111-1111-1111-111111111111";
        let alb_id = "22222222-2222-2222-2222-222222222222";
        let album: Album = serde_json::from_value(serde_json::json!({
            "id": alb_id,
            "title": "Группа крови",
            "album_artist_id": art_id,
            "release_date": null,
            "year": 1988,
            "description": null,
            "album_type": null,
            "cover_path": null,
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
        let track: Track = serde_json::from_value(serde_json::json!({
            "id": "33333333-3333-3333-3333-333333333333",
            "album_id": alb_id,
            "title": "Звезда по имени Солнце",
            "track_number": 1,
            "disc_number": 1,
            "duration_ms": 225000,
            "file_path": "/music/zvezda.flac",
            "file_format": "flac",
            "file_size": 1000,
            "bitrate": null,
            "sample_rate": 44100,
            "channels": 2,
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap();
        let mut artists = HashMap::new();
        artists.insert(art_id.to_string(), "Виктор Цой".to_string());

        let by_title = local_search_tracks(&[track.clone()], &[album.clone()], &artists, "звезда");
        assert_eq!(by_title.len(), 1);
        let by_artist = local_search_tracks(&[track.clone()], &[album.clone()], &artists, "цой");
        assert_eq!(by_artist.len(), 1);
        let by_album = local_search_tracks(&[track], &[album], &artists, "КРОВИ");
        assert_eq!(by_album.len(), 1);
    }
}
