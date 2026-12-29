use crate::error::SharedError;
use crate::models::*;
use crate::pairing::*;
use serde_json::{json, Value};

/// Thin async client for the Harmonia REST API.
pub struct ApiClient {
    pub base_url: String,
    pub token: String,
    pub client: reqwest::Client,
}

impl ApiClient {
    pub fn new(base_url: &str, token: &str) -> Self {
        let base_url = base_url.trim_end_matches('/').to_string();
        Self {
            base_url,
            token: token.to_string(),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .expect("failed to build HTTP client"),
        }
    }

    fn api(&self, path: &str) -> String {
        format!("{}/api/v1{}", self.base_url, path)
    }

    fn auth(&self) -> reqwest::header::HeaderMap {
        let mut h = reqwest::header::HeaderMap::new();
        if !self.token.is_empty() {
            h.insert(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.token).parse().unwrap(),
            );
        }
        h
    }

    async fn map_error(res: reqwest::Response) -> SharedError {
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return SharedError::Unauthorized;
        }
        let body = res.text().await.unwrap_or_default();
        if status == reqwest::StatusCode::NOT_FOUND {
            let parsed = serde_json::from_str::<Value>(&body).ok();
            let message = parsed
                .as_ref()
                .and_then(|v| v.get("error").or_else(|| v.get("message")))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    let trimmed = body.trim();
                    if trimmed.is_empty() {
                        "endpoint or resource not found (server may need update/restart)"
                            .to_string()
                    } else {
                        trimmed.to_string()
                    }
                });
            return SharedError::NotFound(message);
        }
        if status == reqwest::StatusCode::CONFLICT {
            let parsed = serde_json::from_str::<Value>(&body).ok();
            let current_revision = parsed
                .as_ref()
                .and_then(|v| v.get("current_revision"))
                .and_then(|v| v.as_i64());
            let message = parsed
                .as_ref()
                .and_then(|v| v.get("error").or_else(|| v.get("message")))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or(body);
            return SharedError::Conflict {
                current_revision,
                message,
            };
        }
        SharedError::Http {
            status: status.as_u16(),
            message: body,
        }
    }

    async fn decode_json_response<T: serde::de::DeserializeOwned>(
        res: reqwest::Response,
    ) -> Result<T, SharedError> {
        if !res.status().is_success() {
            return Err(Self::map_error(res).await);
        }
        Ok(res.json::<T>().await?)
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, SharedError> {
        let url = self.api(path);
        let res = self.client.get(&url).headers(self.auth()).send().await?;
        Self::decode_json_response(res).await
    }

    async fn post_json<B: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, SharedError> {
        let url = self.api(path);
        let res = self
            .client
            .post(&url)
            .headers(self.auth())
            .json(body)
            .send()
            .await?;
        Self::decode_json_response(res).await
    }

    async fn put_json<B: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, SharedError> {
        let url = self.api(path);
        let res = self
            .client
            .put(&url)
            .headers(self.auth())
            .json(body)
            .send()
            .await?;
        Self::decode_json_response(res).await
    }

    async fn delete(&self, path: &str) -> Result<Value, SharedError> {
        let url = self.api(path);
        let res = self.client.delete(&url).headers(self.auth()).send().await?;
        if !res.status().is_success() {
            return Err(Self::map_error(res).await);
        }
        Ok(res.json::<Value>().await.unwrap_or(json!({})))
    }

    // ---- health / library ----

    pub async fn health(&self) -> Result<Value, SharedError> {
        let url = self.api("/health");
        let res = self.client.get(&url).send().await?;
        let status = res.status();
        if !status.is_success() {
            let msg = res.text().await.unwrap_or_default();
            return Err(SharedError::Http {
                status: status.as_u16(),
                message: msg,
            });
        }
        Ok(res.json::<Value>().await?)
    }

    pub async fn health_info(&self) -> Result<ServerHealth, SharedError> {
        let url = self.api("/health");
        let res = self
            .client
            .get(&url)
            .timeout(std::time::Duration::from_secs(4))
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
        Ok(res.json::<ServerHealth>().await?)
    }

    pub async fn network_endpoints(&self) -> Result<NetworkEndpointsResponse, SharedError> {
        self.get_json("/network/endpoints").await
    }

    pub async fn library(&self) -> Result<LibraryInfo, SharedError> {
        self.get_json("/library").await
    }

    pub async fn revision(&self) -> Result<LibraryStatus, SharedError> {
        // /library/revision returns { revision } only; normalize
        let v: Value = self.get_json("/library/revision").await?;
        let revision = v.get("revision").and_then(|r| r.as_i64()).unwrap_or(0);
        Ok(LibraryStatus {
            revision,
            last_scan: None,
            last_update: None,
        })
    }

    pub async fn artists(&self) -> Result<Vec<Artist>, SharedError> {
        self.get_json("/artists").await
    }

    pub async fn albums(&self) -> Result<Vec<Album>, SharedError> {
        self.get_json("/albums").await
    }

    pub async fn tracks(&self) -> Result<Vec<Track>, SharedError> {
        self.get_json("/tracks").await
    }

    pub async fn track(&self, id: uuid::Uuid) -> Result<TrackWithArtists, SharedError> {
        self.get_json(&format!("/tracks/{}", id)).await
    }

    pub async fn album(&self, id: uuid::Uuid) -> Result<Album, SharedError> {
        self.get_json(&format!("/albums/{}", id)).await
    }

    pub async fn album_tracks(&self, id: uuid::Uuid) -> Result<Vec<Track>, SharedError> {
        self.get_json(&format!("/albums/{}/tracks", id)).await
    }

    pub async fn artist(&self, id: uuid::Uuid) -> Result<Artist, SharedError> {
        self.get_json(&format!("/artists/{}", id)).await
    }

    pub async fn artist_albums(&self, id: uuid::Uuid) -> Result<Vec<Album>, SharedError> {
        self.get_json(&format!("/artists/{}/albums", id)).await
    }

    pub async fn search(&self, q: &str) -> Result<Vec<Track>, SharedError> {
        self.get_json(&format!("/search?q={}", urlencoding(q)))
            .await
    }

    pub async fn search_catalog(&self, q: &str) -> Result<SearchResponse, SharedError> {
        self.get_json(&format!("/search/catalog?q={}", urlencoding(q)))
            .await
    }

    pub async fn scan(&self) -> Result<Value, SharedError> {
        self.post_json("/library/scan", &json!({})).await
    }

    pub async fn scan_start(&self) -> Result<ScanProgressStatus, SharedError> {
        self.post_json("/library/scan/start", &json!({})).await
    }

    pub async fn scan_status(&self) -> Result<ScanProgressStatus, SharedError> {
        self.get_json("/library/scan/status").await
    }

    pub async fn scan_cancel(&self) -> Result<ScanProgressStatus, SharedError> {
        self.post_json("/library/scan/cancel", &json!({})).await
    }

    pub async fn library_folder(&self) -> Result<LibraryFolderConfig, SharedError> {
        self.get_json("/library/folder").await
    }

    pub async fn set_library_folder(&self, path: &str) -> Result<LibraryFolderConfig, SharedError> {
        self.put_json(
            "/library/folder",
            &SetLibraryFolderRequest {
                path: path.to_string(),
            },
        )
        .await
    }

    pub async fn update_track_metadata(
        &self,
        id: uuid::Uuid,
        req: &TrackMetadataEditRequest,
    ) -> Result<TrackMetadataUpdateResult, SharedError> {
        self.put_json(&format!("/tracks/{}/metadata", id), req)
            .await
    }

    pub async fn playlists(&self) -> Result<Vec<Playlist>, SharedError> {
        self.get_json("/playlists").await
    }

    pub async fn playlist_detail(
        &self,
        playlist_id: uuid::Uuid,
    ) -> Result<PlaylistDetail, SharedError> {
        self.get_json(&format!("/playlists/{}", playlist_id)).await
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        description: Option<&str>,
    ) -> Result<Playlist, SharedError> {
        self.post_json(
            "/playlists",
            &json!({ "name": name, "description": description }),
        )
        .await
    }

    pub async fn rename_playlist(
        &self,
        playlist_id: uuid::Uuid,
        req: &RenamePlaylistRequest,
    ) -> Result<Playlist, SharedError> {
        self.put_json(&format!("/playlists/{}", playlist_id), req)
            .await
    }

    pub async fn delete_playlist(&self, playlist_id: uuid::Uuid) -> Result<Value, SharedError> {
        self.delete(&format!("/playlists/{}", playlist_id)).await
    }

    pub async fn playlist_tracks(
        &self,
        playlist_id: uuid::Uuid,
    ) -> Result<Vec<PlaylistTrackEntry>, SharedError> {
        self.get_json(&format!("/playlists/{}/tracks", playlist_id))
            .await
    }

    pub async fn add_playlist_track(
        &self,
        playlist_id: uuid::Uuid,
        track_id: uuid::Uuid,
    ) -> Result<PlaylistTrackEntry, SharedError> {
        self.add_playlist_track_with_revision(
            playlist_id,
            &AddPlaylistTrackRequest {
                track_id,
                expected_revision: None,
            },
        )
        .await
    }

    pub async fn add_playlist_track_with_revision(
        &self,
        playlist_id: uuid::Uuid,
        req: &AddPlaylistTrackRequest,
    ) -> Result<PlaylistTrackEntry, SharedError> {
        self.post_json(&format!("/playlists/{}/tracks", playlist_id), req)
            .await
    }

    pub async fn remove_playlist_track(
        &self,
        playlist_id: uuid::Uuid,
        entry_id: uuid::Uuid,
        expected_revision: Option<i64>,
    ) -> Result<PlaylistDetail, SharedError> {
        let url = match expected_revision {
            Some(rev) => format!(
                "/playlists/{}/tracks/{}?expected_revision={}",
                playlist_id, entry_id, rev
            ),
            None => format!("/playlists/{}/tracks/{}", playlist_id, entry_id),
        };
        let res = self
            .client
            .delete(&self.api(&url))
            .headers(self.auth())
            .send()
            .await?;
        Self::decode_json_response(res).await
    }

    pub async fn reorder_playlist_tracks(
        &self,
        playlist_id: uuid::Uuid,
        req: &ReorderPlaylistTracksRequest,
    ) -> Result<PlaylistDetail, SharedError> {
        self.put_json(&format!("/playlists/{}/tracks/order", playlist_id), req)
            .await
    }

    pub async fn upload_playlist_artwork(
        &self,
        playlist_id: uuid::Uuid,
        filename: &str,
        content_type: &str,
        bytes: &[u8],
        expected_revision: Option<i64>,
    ) -> Result<Playlist, SharedError> {
        let (boundary, body) = build_multipart_image_body("artwork", filename, content_type, bytes);
        let mut headers = self.auth();
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={}", boundary)
                .parse()
                .unwrap(),
        );
        let path = match expected_revision {
            Some(rev) => format!(
                "/playlists/{}/artwork?expected_revision={}",
                playlist_id, rev
            ),
            None => format!("/playlists/{}/artwork", playlist_id),
        };
        let res = self
            .client
            .post(&self.api(&path))
            .headers(headers)
            .body(body)
            .send()
            .await?;
        Self::decode_json_response(res).await
    }

    pub async fn playlist_artwork(&self, playlist_id: uuid::Uuid) -> Result<Vec<u8>, SharedError> {
        let res = self
            .client
            .get(&self.api(&format!("/playlists/{}/artwork", playlist_id)))
            .headers(self.auth())
            .send()
            .await?;
        if !res.status().is_success() {
            return Err(Self::map_error(res).await);
        }
        Ok(res.bytes().await?.to_vec())
    }

    // ---- pairing ----

    pub async fn create_pairing_session(&self) -> Result<PairingSession, SharedError> {
        self.post_json("/pairing/sessions", &json!({})).await
    }

    pub async fn pairing_session(&self, pairing_id: &str) -> Result<PairingSession, SharedError> {
        self.get_json(&format!("/pairing/sessions/{}", pairing_id))
            .await
    }

    pub async fn submit_pairing_request(&self, req: &PairingRequest) -> Result<Value, SharedError> {
        self.post_json("/pairing/requests", req).await
    }

    /// Poll a pairing request, authenticated with the one-time delivery
    /// capability in the Authorization header (never in the URL or query).
    /// While the delivery is pending and unexpired, every poll returns the
    /// identical encrypted payload. 410 once the delivery has expired.
    pub async fn pairing_status(&self, id: &str, capability: &str) -> Result<Value, SharedError> {
        let url = self.api(&format!("/pairing/requests/{}", id));
        let res = self
            .client
            .get(&url)
            .headers(bearer(capability))
            .send()
            .await?;
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(SharedError::Unauthorized);
        }
        if !status.is_success() {
            let msg = res.text().await.unwrap_or_default();
            return Err(SharedError::Http {
                status: status.as_u16(),
                message: msg,
            });
        }
        Ok(res.json::<Value>().await?)
    }

    /// Acknowledge receipt of the encrypted delivery. Idempotent: a duplicate
    /// ACK succeeds. Clears the server-side ciphertext; the device token
    /// stays valid.
    pub async fn ack_pairing_request(
        &self,
        id: &str,
        capability: &str,
    ) -> Result<DeliveryAck, SharedError> {
        let url = self.api(&format!("/pairing/requests/{}/ack", id));
        let res = self
            .client
            .post(&url)
            .headers(bearer(capability))
            .send()
            .await?;
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(SharedError::Unauthorized);
        }
        if !status.is_success() {
            let msg = res.text().await.unwrap_or_default();
            return Err(SharedError::Http {
                status: status.as_u16(),
                message: msg,
            });
        }
        Ok(res.json::<DeliveryAck>().await?)
    }

    pub async fn pending_pairing_requests(
        &self,
    ) -> Result<Vec<PendingPairingRequest>, SharedError> {
        self.get_json("/pairing/requests/pending").await
    }

    pub async fn approve_pairing_request(&self, id: &str) -> Result<PairingApproval, SharedError> {
        self.post_json(&format!("/pairing/requests/{}/approve", id), &json!({}))
            .await
    }

    pub async fn reject_pairing_request(&self, id: &str) -> Result<Value, SharedError> {
        self.post_json(&format!("/pairing/requests/{}/reject", id), &json!({}))
            .await
    }

    pub async fn devices(&self) -> Result<Vec<Device>, SharedError> {
        self.get_json("/devices").await
    }

    pub async fn revoke_device(&self, id: &str) -> Result<Value, SharedError> {
        self.delete(&format!("/devices/{}", id)).await
    }

    /// Permanently deletes a single revoked device on the server.
    pub async fn delete_revoked_device(&self, id: &str) -> Result<Value, SharedError> {
        self.delete(&format!("/devices/revoked/{}", urlencoding(id)))
            .await
    }

    /// Permanently deletes all revoked devices on the server.
    pub async fn delete_all_revoked_devices(&self) -> Result<Value, SharedError> {
        self.delete("/devices/revoked").await
    }

    pub async fn rename_device(&self, id: &str, name: &str) -> Result<Device, SharedError> {
        let url = self.api(&format!("/devices/{}", id));
        let res = self
            .client
            .patch(&url)
            .headers(self.auth())
            .json(&json!({ "name": name }))
            .send()
            .await?;
        let status = res.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(SharedError::Unauthorized);
        }
        if !status.is_success() {
            let msg = res.text().await.unwrap_or_default();
            return Err(SharedError::Http {
                status: status.as_u16(),
                message: msg,
            });
        }
        Ok(res.json::<Device>().await?)
    }
}

fn urlencoding(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

pub fn build_multipart_image_body(
    field_name: &str,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
) -> (String, Vec<u8>) {
    let safe_filename: String = filename
        .chars()
        .filter(|c| !matches!(c, '"' | '\r' | '\n' | '\\'))
        .collect();
    let boundary = format!("----HarmoniaBoundary{}", uuid::Uuid::new_v4().simple());
    let mut body = Vec::with_capacity(bytes.len() + 256);
    body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n",
            field_name,
            if safe_filename.is_empty() {
                "cover.png"
            } else {
                &safe_filename
            }
        )
        .as_bytes(),
    );
    body.extend_from_slice(format!("Content-Type: {}\r\n\r\n", content_type).as_bytes());
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
    (boundary, body)
}

fn bearer(capability: &str) -> reqwest::header::HeaderMap {
    let mut h = reqwest::header::HeaderMap::new();
    h.insert(
        reqwest::header::AUTHORIZATION,
        format!("Bearer {}", capability).parse().unwrap(),
    );
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Minimal single-request HTTP/1.1 mock: captures the raw request, replies
    /// with a fixed JSON body. No new dependencies needed.
    async fn mock_server(response: &str) -> (String, tokio::sync::oneshot::Receiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let response = response.to_string();
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut data = Vec::new();
            loop {
                let mut buf = vec![0u8; 4096];
                let n = sock.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if data.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&data).to_string());
            let body = response.as_bytes();
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                response
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });
        (format!("http://127.0.0.1:{}", addr.port()), rx)
    }

    #[tokio::test]
    async fn pairing_poll_and_ack_use_bearer_header_not_url() {
        let cap = "c".repeat(64);

        // poll: Bearer capability in the header, nothing in the URL, no static token
        let (base, req_rx) =
            mock_server(r#"{"status":"approved_delivery_pending","encrypted_payload":"aa"}"#).await;
        let client = ApiClient::new(&base, "static-token");
        let v = client.pairing_status("req-123", &cap).await.unwrap();
        assert_eq!(v["status"], "approved_delivery_pending");
        let req = req_rx.await.unwrap();
        let line = req.lines().next().unwrap();
        assert!(
            line == "GET /api/v1/pairing/requests/req-123 HTTP/1.1",
            "poll URL must carry no query or path secret: {}",
            line
        );
        let lower = req.to_lowercase();
        assert!(lower.contains(&format!("authorization: bearer {}", cap).to_lowercase()));
        assert!(!lower.contains("static-token"));

        // ACK: same rules, POST to /ack, and the body deserializes to DeliveryAck
        let (base, req_rx) = mock_server(
            r#"{"status":"delivery_acknowledged","acknowledged_at":"2026-11-25T12:00:00Z"}"#,
        )
        .await;
        let client = ApiClient::new(&base, "static-token");
        let ack = client.ack_pairing_request("req-123", &cap).await.unwrap();
        assert_eq!(ack.status, "delivery_acknowledged");
        assert_eq!(ack.acknowledged_at.as_deref(), Some("2026-11-25T12:00:00Z"));
        let req = req_rx.await.unwrap();
        let line = req.lines().next().unwrap();
        assert!(
            line == "POST /api/v1/pairing/requests/req-123/ack HTTP/1.1",
            "ACK URL must carry no query or path secret: {}",
            line
        );
        let lower = req.to_lowercase();
        assert!(lower.contains(&format!("authorization: bearer {}", cap).to_lowercase()));
        assert!(!lower.contains("static-token"));
    }

    #[tokio::test]
    async fn client_maps_409_conflict_and_builds_valid_multipart_body() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"error":"revision mismatch","current_revision":7}"#;
            let resp = format!(
                "HTTP/1.1 409 Conflict\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });

        let client = ApiClient::new(&format!("http://127.0.0.1:{}", addr.port()), "tok");
        let err = client
            .rename_playlist(
                uuid::Uuid::new_v4(),
                &RenamePlaylistRequest {
                    name: "New Name".into(),
                    description: None,
                    expected_revision: Some(5),
                },
            )
            .await
            .unwrap_err();
        match err {
            SharedError::Conflict {
                current_revision,
                message,
            } => {
                assert_eq!(current_revision, Some(7));
                assert!(message.contains("revision mismatch"));
            }
            other => panic!("expected Conflict, got {:?}", other),
        }

        let (boundary, mp) =
            build_multipart_image_body("artwork", "cover\".png", "image/png", &[1, 2, 3]);
        let mp_str = String::from_utf8_lossy(&mp);
        assert!(mp_str.contains(&format!("--{}", boundary)));
        assert!(mp_str.contains("filename=\"cover.png\""));
        assert!(mp_str.ends_with(&format!("--{}--\r\n", boundary)));
    }

    #[tokio::test]
    async fn not_found_error_mapping_and_revoked_device_delete_routes() {
        // 1. Empty 404 body maps cleanly without blank "not found: "
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let resp = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });
        let client = ApiClient::new(&format!("http://127.0.0.1:{}", addr.port()), "tok");
        let err = client.create_playlist("Test", None).await.unwrap_err();
        match err {
            SharedError::NotFound(msg) => {
                assert!(msg.contains("server may need update"));
            }
            other => panic!("expected NotFound, got {:?}", other),
        }

        // 2. JSON 404 body extracts clean error text
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 2048];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"error":"playlist not found"}"#;
            let resp = format!(
                "HTTP/1.1 404 Not Found\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            let _ = sock.shutdown().await;
        });
        let client = ApiClient::new(&format!("http://127.0.0.1:{}", addr.port()), "tok");
        let err = client
            .add_playlist_track(uuid::Uuid::new_v4(), uuid::Uuid::new_v4())
            .await
            .unwrap_err();
        match err {
            SharedError::NotFound(msg) => assert_eq!(msg, "playlist not found"),
            other => panic!("expected NotFound, got {:?}", other),
        }

        // 3. Single and bulk revoked device deletion endpoints
        let (base, req_rx) = mock_server(r#"{"deleted":true,"id":"dev-1"}"#).await;
        let client = ApiClient::new(&base, "tok");
        let res = client.delete_revoked_device("dev-1").await.unwrap();
        assert_eq!(res["deleted"], true);
        let raw_req = req_rx.await.unwrap();
        assert_eq!(
            raw_req.lines().next().unwrap(),
            "DELETE /api/v1/devices/revoked/dev-1 HTTP/1.1"
        );

        let (base, req_rx) = mock_server(r#"{"deleted_count":2}"#).await;
        let client = ApiClient::new(&base, "tok");
        let res = client.delete_all_revoked_devices().await.unwrap();
        assert_eq!(res["deleted_count"], 2);
        let raw_req = req_rx.await.unwrap();
        assert_eq!(
            raw_req.lines().next().unwrap(),
            "DELETE /api/v1/devices/revoked HTTP/1.1"
        );
    }

    #[tokio::test]
    async fn network_endpoints_uses_bearer_auth_and_deserializes() {
        let body = r#"{
            "server_id": "srv-1",
            "server_name": "Studio",
            "endpoints": [
                {"url": "http://192.168.1.50:8083", "kind": "lan"},
                {"url": "http://uwupc.tail738802.ts.net:8083", "kind": "tailscale_dns"},
                {"url": "http://100.78.60.25:8083", "kind": "tailscale_ip"}
            ],
            "tailscale_connected": true,
            "tailscale_ip": "100.78.60.25",
            "magic_dns": "uwupc.tail738802.ts.net"
        }"#;
        let (base, req_rx) = mock_server(body).await;
        let client = ApiClient::new(&base, "my-secret-token");
        let resp = client.network_endpoints().await.unwrap();
        assert_eq!(resp.server_id, "srv-1");
        assert_eq!(resp.server_name, "Studio");
        assert!(resp.tailscale_connected);
        assert_eq!(resp.tailscale_ip.as_deref(), Some("100.78.60.25"));
        assert_eq!(resp.magic_dns.as_deref(), Some("uwupc.tail738802.ts.net"));
        assert_eq!(resp.endpoints.len(), 3);
        assert_eq!(resp.endpoints[0].kind, EndpointKind::Lan);
        assert_eq!(resp.endpoints[1].kind, EndpointKind::TailscaleDns);
        assert_eq!(resp.endpoints[2].kind, EndpointKind::TailscaleIp);

        let raw_req = req_rx.await.unwrap();
        assert_eq!(
            raw_req.lines().next().unwrap(),
            "GET /api/v1/network/endpoints HTTP/1.1"
        );
        assert!(raw_req
            .to_lowercase()
            .contains("authorization: bearer my-secret-token"));
    }
}
