use std::fmt;
use std::net::IpAddr;

use chrono::{DateTime, Utc};
use harmonia_shared::{encode_pairing_qr_uri, PairingApproval, PairingPayload};

use crate::i18n::{self, Locale, PairingState};

/// Errors produced when capturing or advancing a Pairing v2.1 approval handoff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalError {
    MissingCapability,
    InvalidCapabilityFormat,
    InvalidExpiryTimestamp,
    AlreadyExpired,
}

impl ApprovalError {
    pub fn to_localized_message(&self, locale: Locale) -> String {
        match (locale, self) {
            (Locale::Ru, Self::MissingCapability) => {
                "Сервер не вернул одноразовый ключ доставки.".to_string()
            }
            (Locale::En, Self::MissingCapability) => {
                "Server did not return a one-time delivery capability.".to_string()
            }
            (Locale::Ru, Self::InvalidCapabilityFormat) => {
                "Некорректный формат 64-символьного hex-ключа доставки.".to_string()
            }
            (Locale::En, Self::InvalidCapabilityFormat) => {
                "Invalid 64-character hex delivery capability format.".to_string()
            }
            (Locale::Ru, Self::InvalidExpiryTimestamp) => {
                "Сервер вернул некорректное время истечения ключа доставки.".to_string()
            }
            (Locale::En, Self::InvalidExpiryTimestamp) => {
                "Server returned an invalid delivery expiration timestamp.".to_string()
            }
            (Locale::Ru, Self::AlreadyExpired) => "Временный ключ доставки уже истёк.".to_string(),
            (Locale::En, Self::AlreadyExpired) => {
                "Temporary delivery capability has already expired.".to_string()
            }
        }
    }
}

/// Ephemeral in-memory representation of an approved device's one-time delivery capability.
///
/// Security invariants:
/// - `delivery_capability` is redacted in `Debug` output so it never enters logs.
/// - Never serialized to preferences, caches, URLs, or QR payloads.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingApprovalHandoff {
    pub device_id: String,
    delivery_capability: String,
    pub expires_at_raw: String,
    pub expires_at: DateTime<Utc>,
}

impl fmt::Debug for PairingApprovalHandoff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingApprovalHandoff")
            .field("device_id", &self.device_id)
            .field("delivery_capability", &"[REDACTED]")
            .field("expires_at_raw", &self.expires_at_raw)
            .finish()
    }
}

impl PairingApprovalHandoff {
    pub fn from_approval(
        approval: PairingApproval,
        now: DateTime<Utc>,
    ) -> Result<Self, ApprovalError> {
        let cap = approval.delivery_capability.trim().to_string();
        if cap.is_empty() {
            return Err(ApprovalError::MissingCapability);
        }
        if cap.len() != 64 || !cap.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ApprovalError::InvalidCapabilityFormat);
        }

        let expires_raw = approval.delivery_expires_at.trim().to_string();
        let parsed = DateTime::parse_from_rfc3339(&expires_raw)
            .map_err(|_| ApprovalError::InvalidExpiryTimestamp)?
            .with_timezone(&Utc);
        if parsed <= now {
            return Err(ApprovalError::AlreadyExpired);
        }

        Ok(Self {
            device_id: approval.device_id,
            delivery_capability: cap,
            expires_at_raw: expires_raw,
            expires_at: parsed,
        })
    }

    pub fn capability(&self) -> &str {
        &self.delivery_capability
    }

    pub fn remaining_seconds(&self, now: DateTime<Utc>) -> i64 {
        (self.expires_at - now).num_seconds().max(0)
    }

    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        now >= self.expires_at
    }
}

/// Ephemeral UI state controller for the Desktop Pairing v2.1 capability handoff panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApprovalHandoffController {
    pub active: Option<PairingApprovalHandoff>,
    pub copied: bool,
    pub expired_notice: bool,
}

impl ApprovalHandoffController {
    pub fn clear(&mut self) {
        self.active = None;
        self.copied = false;
        self.expired_notice = false;
    }

    pub fn handle_result(
        &mut self,
        res: Result<PairingApproval, String>,
        locale: Locale,
        now: DateTime<Utc>,
    ) -> PairingState {
        self.copied = false;
        self.expired_notice = false;
        match res {
            Ok(approval) => {
                if approval.delivery_capability.trim().is_empty() {
                    self.active = None;
                    return PairingState::ApprovedAuto {
                        device_id: approval.device_id,
                    };
                }
                match PairingApprovalHandoff::from_approval(approval, now) {
                    Ok(handoff) => {
                        let remaining = handoff.remaining_seconds(now);
                        let dev = handoff.device_id.clone();
                        self.active = Some(handoff);
                        PairingState::Approved {
                            device_id: dev,
                            remaining_secs: remaining,
                        }
                    }
                    Err(err) => {
                        self.active = None;
                        if err == ApprovalError::AlreadyExpired {
                            self.expired_notice = true;
                            PairingState::ApprovalExpired
                        } else {
                            PairingState::ApprovalFailed(err.to_localized_message(locale))
                        }
                    }
                }
            }
            Err(err_msg) => {
                self.active = None;
                PairingState::ApprovalFailed(err_msg)
            }
        }
    }

    /// Advances expiry state; returns `true` when an active handoff transitioned to expired.
    pub fn tick(&mut self, now: DateTime<Utc>) -> bool {
        let Some(ref handoff) = self.active else {
            return false;
        };
        if handoff.is_expired(now) {
            self.active = None;
            self.copied = false;
            self.expired_notice = true;
            true
        } else {
            false
        }
    }

    pub fn dismiss(&mut self) {
        self.clear();
    }

    pub fn copy_with(
        &mut self,
        write_clipboard: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        let Some(ref handoff) = self.active else {
            return Err("No active delivery capability".to_string());
        };
        write_clipboard(handoff.capability())?;
        self.copied = true;
        Ok(())
    }

    pub fn countdown_label(&self, locale: Locale, now: DateTime<Utc>) -> String {
        let Some(ref handoff) = self.active else {
            return String::new();
        };
        let secs = handoff.remaining_seconds(now);
        let formatted_exp = handoff.expires_at.format("%H:%M:%S UTC").to_string();
        i18n::format_capability_countdown(locale, secs, &formatted_exp)
    }
}

/// Validates and normalizes a plain HTTP URL against the current TLS policy
/// (rejecting `https://` and `wss://` cleanly with no silent downgrade).
pub fn validate_http_server_url(raw: &str, locale: Locale) -> Result<String, UrlValidationError> {
    harmonia_shared::normalize_http_server_url(raw).map_err(|err| match err {
        harmonia_shared::ServerUrlError::Empty => {
            UrlValidationError::Empty(i18n::format_empty_url_error(locale))
        }
        harmonia_shared::ServerUrlError::UnsupportedTls => {
            UrlValidationError::UnsupportedTls(i18n::format_unsupported_tls_error(locale))
        }
        harmonia_shared::ServerUrlError::UnsupportedScheme(scheme) => {
            UrlValidationError::InvalidScheme(i18n::format_unsupported_scheme_error(
                locale, &scheme,
            ))
        }
        harmonia_shared::ServerUrlError::Invalid(msg) => UrlValidationError::Invalid(msg),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlValidationError {
    Empty(String),
    UnsupportedTls(String),
    InvalidScheme(String),
    LoopbackNotReachable(String),
    Invalid(String),
}

impl UrlValidationError {
    pub fn message(&self) -> &str {
        match self {
            Self::Empty(m)
            | Self::UnsupportedTls(m)
            | Self::InvalidScheme(m)
            | Self::LoopbackNotReachable(m)
            | Self::Invalid(m) => m,
        }
    }
}

/// Detects localhost / loopback / unspecified host addresses that are unreachable from an
/// external Android device scanning a Desktop pairing QR code.
pub fn is_loopback_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw.trim()) else {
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

/// Resolves the advertised server URL placed inside a Pairing v2.1 QR payload.
///
/// - Never silently overwrites an explicitly configured external `advertised_url`.
/// - Never invents an address.
/// - Blocks loopback URLs (`localhost`, `127.0.0.1`, `::1`, `0.0.0.0`) so Android never attempts to
///   connect to its own loopback interface.
/// - Enforces plain `http://` policy (rejecting `https://` / `wss://` clearly).
pub fn resolve_pairing_qr_url(
    advertised_url: &str,
    desktop_server_url: &str,
    locale: Locale,
) -> Result<String, UrlValidationError> {
    let advertised = advertised_url.trim();
    if !advertised.is_empty() {
        let valid = validate_http_server_url(advertised, locale)?;
        if is_loopback_url(&valid) {
            return Err(UrlValidationError::LoopbackNotReachable(
                i18n::format_loopback_qr_error(locale),
            ));
        }
        return Ok(valid);
    }

    let valid_desktop = validate_http_server_url(desktop_server_url, locale)?;
    if is_loopback_url(&valid_desktop) {
        return Err(UrlValidationError::LoopbackNotReachable(
            i18n::format_loopback_qr_error(locale),
        ));
    }
    Ok(valid_desktop)
}

/// Resolves the primary server URL and prioritized fallback endpoints for a Pairing QR payload.
///
/// - Preserves an explicitly configured `advertised_url` as the primary URL (rejecting loopback
///   and TLS schemes), and appends non-loopback `server_endpoints` / local Tailscale fallback.
/// - When `advertised_url` is blank and `desktop_server_url` is loopback, falls back to the first
///   reachable endpoint from `server_endpoints` or `local_tailscale` (`(addr, http_port)`).
pub fn resolve_pairing_qr_endpoints(
    advertised_url: &str,
    desktop_server_url: &str,
    server_endpoints: &[String],
    local_tailscale: Option<(&str, u16)>,
    locale: Locale,
) -> Result<(String, Vec<String>), UrlValidationError> {
    let mut extras: Vec<String> = Vec::new();
    for ep in server_endpoints {
        if let Ok(valid) = validate_http_server_url(ep, locale) {
            if !is_loopback_url(&valid) {
                extras.push(valid);
            }
        }
    }
    if let Some((addr, port)) = local_tailscale {
        let host = addr.trim().trim_end_matches('.');
        if !host.is_empty() {
            let candidate = format!("http://{}:{}", host, port);
            if let Ok(valid) = validate_http_server_url(&candidate, locale) {
                if !is_loopback_url(&valid) {
                    extras.push(valid);
                }
            }
        }
    }

    let advertised = advertised_url.trim();
    let primary = if !advertised.is_empty() {
        resolve_pairing_qr_url(advertised, desktop_server_url, locale)?
    } else if !is_loopback_url(desktop_server_url) {
        validate_http_server_url(desktop_server_url, locale)?
    } else {
        let prioritized = harmonia_shared::prioritize_endpoints(&extras);
        prioritized.into_iter().next().ok_or_else(|| {
            UrlValidationError::LoopbackNotReachable(i18n::format_loopback_qr_error(locale))
        })?
    };

    let mut all = Vec::with_capacity(1 + extras.len());
    all.push(primary.clone());
    all.extend(extras);
    let prioritized = harmonia_shared::prioritize_endpoints(&all);
    let mut deduped = Vec::with_capacity(prioritized.len());
    deduped.push(primary.clone());
    for u in prioritized {
        if u != primary && !deduped.contains(&u) {
            deduped.push(u);
        }
    }
    Ok((primary, deduped))
}

/// Builds the QR payload URI (`harmonia://pair?payload=<base64url>`) from ephemeral session fields.
pub fn build_pairing_qr_uri(payload: &PairingPayload) -> Result<String, String> {
    encode_pairing_qr_uri(payload).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use tempfile_or_tempdir_helper::temp_prefs_file;

    mod tempfile_or_tempdir_helper {
        use std::path::PathBuf;
        pub fn temp_prefs_file(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!(
                "harmonia_pairing_test_{}_{}_{}",
                name,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let _ = std::fs::create_dir_all(&dir);
            dir.join("preferences.json")
        }
    }

    fn sample_approval(capability: &str, offset_secs: i64, now: DateTime<Utc>) -> PairingApproval {
        PairingApproval {
            device_id: "android-dev-1".to_string(),
            status: "approved".to_string(),
            delivery_capability: capability.to_string(),
            delivery_expires_at: (now + Duration::seconds(offset_secs)).to_rfc3339(),
        }
    }

    #[test]
    fn approval_retains_capability_and_expires_cleanly() {
        let now = Utc::now();
        let cap = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let mut ctrl = ApprovalHandoffController::default();

        let state = ctrl.handle_result(Ok(sample_approval(cap, 120, now)), Locale::En, now);
        assert!(matches!(state, PairingState::Approved { .. }));
        assert_eq!(ctrl.active.as_ref().map(|a| a.capability()), Some(cap));
        assert!(!ctrl.expired_notice);

        // Advance time past expiration -> clears capability immediately
        assert!(!ctrl.tick(now + Duration::seconds(60)));
        assert!(ctrl.active.is_some());
        assert!(ctrl.tick(now + Duration::seconds(121)));
        assert!(ctrl.active.is_none());
        assert!(ctrl.expired_notice);
    }

    #[test]
    fn approval_failure_and_already_expired_clear_capability() {
        let now = Utc::now();
        let cap = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let mut ctrl = ApprovalHandoffController::default();
        ctrl.handle_result(Ok(sample_approval(cap, 60, now)), Locale::Ru, now);
        assert!(ctrl.active.is_some());

        // Subsequent failure clears previous capability
        let fail_state = ctrl.handle_result(Err("HTTP 500".into()), Locale::Ru, now);
        assert!(matches!(fail_state, PairingState::ApprovalFailed(_)));
        assert!(ctrl.active.is_none());

        // Already-expired timestamp on approval is rejected and not retained
        let expired_state = ctrl.handle_result(Ok(sample_approval(cap, -5, now)), Locale::En, now);
        assert_eq!(expired_state, PairingState::ApprovalExpired);
        assert!(ctrl.active.is_none());
        assert!(ctrl.expired_notice);
    }

    #[test]
    fn dismissal_clears_capability_and_clipboard_copy_works() {
        let now = Utc::now();
        let cap = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
        let mut ctrl = ApprovalHandoffController::default();
        ctrl.handle_result(Ok(sample_approval(cap, 90, now)), Locale::En, now);

        let mut clipboard_buf = String::new();
        ctrl.copy_with(|v| {
            clipboard_buf = v.to_string();
            Ok(())
        })
        .unwrap();
        assert_eq!(clipboard_buf, cap);
        assert!(ctrl.copied);

        ctrl.dismiss();
        assert!(ctrl.active.is_none());
        assert!(!ctrl.copied);
        assert!(!ctrl.expired_notice);
    }

    #[test]
    fn capability_never_leaks_to_debug_or_preferences() {
        let now = Utc::now();
        let secret_cap = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef";
        let mut ctrl = ApprovalHandoffController::default();
        ctrl.handle_result(Ok(sample_approval(secret_cap, 90, now)), Locale::Ru, now);

        let debug_str = format!("{:?}", ctrl);
        assert!(!debug_str.contains(secret_cap));
        assert!(debug_str.contains("[REDACTED]"));

        // Non-secret preference writes must never store capability or token
        let prefs = temp_prefs_file("no_cap_leak");
        i18n::save_persisted_locale(&prefs, Locale::Ru).unwrap();
        i18n::save_pairing_server_url(&prefs, "http://100.78.60.25:8083").unwrap();
        let raw_prefs = std::fs::read_to_string(&prefs).unwrap();
        assert!(!raw_prefs.contains(secret_cap));
        assert!(!raw_prefs.contains("delivery_capability"));
        let _ = std::fs::remove_dir_all(prefs.parent().unwrap());
    }

    #[test]
    fn qr_url_blocks_loopback_preserves_external_and_rejects_tls() {
        for loopback in [
            "http://127.0.0.1:8083",
            "http://localhost:8083",
            "http://[::1]:8083",
            "http://0.0.0.0:8083",
        ] {
            assert!(
                is_loopback_url(loopback),
                "expected loopback for {}",
                loopback
            );
            let res = resolve_pairing_qr_url("", loopback, Locale::Ru);
            assert!(matches!(
                res,
                Err(UrlValidationError::LoopbackNotReachable(_))
            ));
            let explicit_res =
                resolve_pairing_qr_url(loopback, "http://100.78.60.25:8083", Locale::En);
            assert!(matches!(
                explicit_res,
                Err(UrlValidationError::LoopbackNotReachable(_))
            ));
        }

        // Configured external advertised URL is preserved even if desktop connects via loopback
        let kept = resolve_pairing_qr_url(
            "http://100.78.60.25:8083/",
            "http://127.0.0.1:8083",
            Locale::En,
        )
        .unwrap();
        assert_eq!(kept, "http://100.78.60.25:8083");

        // Blank advertised URL uses desktop URL when desktop URL is already external
        let from_desktop =
            resolve_pairing_qr_url("", "http://192.168.1.42:8083", Locale::Ru).unwrap();
        assert_eq!(from_desktop, "http://192.168.1.42:8083");

        // TLS schemes rejected without silent downgrade
        assert!(matches!(
            validate_http_server_url("https://music.example.com:8083", Locale::Ru),
            Err(UrlValidationError::UnsupportedTls(_))
        ));
        assert!(matches!(
            validate_http_server_url("wss://100.78.60.25:8083", Locale::En),
            Err(UrlValidationError::UnsupportedTls(_))
        ));
    }

    #[test]
    fn desktop_qr_generation_uses_unpadded_harmonia_deep_link_without_secrets() {
        let payload = PairingPayload {
            version: harmonia_shared::PAIRING_VERSION,
            server_url: "http://100.78.60.25:8083".to_string(),
            pairing_id: "019d8f34-1234-7abc-8000-abcdef012345".to_string(),
            pairing_code: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
            expires_at: "2026-11-26T15:30:00Z".to_string(),
            endpoints: Vec::new(),
        };

        let uri = build_pairing_qr_uri(&payload).expect("build desktop pairing QR URI");
        let encoded_query = uri
            .strip_prefix("harmonia://pair?payload=")
            .expect("generated QR must use harmonia://pair?payload= scheme/host");
        assert!(!encoded_query.is_empty());
        assert!(!encoded_query.contains('='));
        assert!(!encoded_query.contains('+'));
        assert!(!encoded_query.contains('/'));
        assert!(!uri.contains("http://"));
        assert!(
            !uri.contains("Bearer")
                && !uri.contains("delivery_capability")
                && !uri.contains("device_token"),
            "pairing QR payload must never carry credentials"
        );

        let decoded_json =
            harmonia_shared::extract_pairing_payload_json(&uri).expect("decode QR URI");
        let roundtrip: PairingPayload = serde_json::from_str(&decoded_json).unwrap();
        assert_eq!(roundtrip, payload);

        let qr = qrcode::QrCode::new(uri.as_bytes()).expect("renderable QR symbol");
        assert!(
            qr.width() > 21,
            "QR code matrix should encode full deep link"
        );
    }

    #[test]
    fn resolve_pairing_qr_endpoints_falls_back_from_loopback_to_tailscale_and_server_eps() {
        let server_eps = vec![
            "http://127.0.0.1:8085".to_string(),
            "http://192.168.1.42:8085".to_string(),
            "http://100.78.60.25:8085".to_string(),
        ];
        let (primary, eps) = resolve_pairing_qr_endpoints(
            "",
            "http://127.0.0.1:8085",
            &server_eps,
            Some(("pc.tailnet.ts.net", 8085)),
            Locale::Ru,
        )
        .expect("should resolve external endpoints");
        assert!(!is_loopback_url(&primary));
        assert!(eps.contains(&primary));
        assert!(eps.contains(&"http://192.168.1.42:8085".to_string()));
        assert!(eps.contains(&"http://100.78.60.25:8085".to_string()));
        assert!(eps.contains(&"http://pc.tailnet.ts.net:8085".to_string()));
        assert!(eps.iter().all(|u| !is_loopback_url(u)));

        // Explicit advertised URL is preserved as primary
        let (explicit_primary, explicit_eps) = resolve_pairing_qr_endpoints(
            "http://192.168.1.99:8083/",
            "http://127.0.0.1:8083",
            &server_eps,
            None,
            Locale::En,
        )
        .expect("explicit advertised url preserved");
        assert_eq!(explicit_primary, "http://192.168.1.99:8083");
        assert_eq!(explicit_eps[0], "http://192.168.1.99:8083");

        // All loopback with no fallback errors cleanly
        let err = resolve_pairing_qr_endpoints(
            "",
            "http://127.0.0.1:8083",
            &["http://localhost:8083".to_string()],
            None,
            Locale::En,
        );
        assert!(matches!(
            err,
            Err(UrlValidationError::LoopbackNotReachable(_))
        ));
    }

    #[test]
    fn v3_empty_capability_approval_succeeds_as_approved_auto() {
        let now = Utc::now();
        let mut ctrl = ApprovalHandoffController::default();
        let approval = sample_approval("", 120, now);

        let state = ctrl.handle_result(Ok(approval), Locale::En, now);
        assert_eq!(
            state,
            PairingState::ApprovedAuto {
                device_id: "android-dev-1".to_string(),
            }
        );
        assert!(ctrl.active.is_none());
        assert!(!ctrl.expired_notice);
    }

    #[test]
    fn desktop_prefs_persist_server_id_and_endpoints_without_secrets() {
        let prefs = temp_prefs_file("v3_prefs_identity");
        i18n::save_server_url(&prefs, "http://100.78.60.25:8083").unwrap();
        i18n::save_server_id(&prefs, "srv-uuid-123").unwrap();
        i18n::save_endpoint_urls(
            &prefs,
            &[
                "http://100.78.60.25:8083".into(),
                "http://192.168.1.50:8083".into(),
            ],
        )
        .unwrap();

        assert_eq!(
            i18n::load_server_url(Some(&prefs)).as_deref(),
            Some("http://100.78.60.25:8083")
        );
        assert_eq!(
            i18n::load_server_id(Some(&prefs)).as_deref(),
            Some("srv-uuid-123")
        );
        assert_eq!(
            i18n::load_endpoint_urls(Some(&prefs)),
            vec![
                "http://100.78.60.25:8083".to_string(),
                "http://192.168.1.50:8083".to_string(),
            ]
        );
        let raw = std::fs::read_to_string(&prefs).unwrap();
        assert!(!raw.contains("token"));
        let _ = std::fs::remove_dir_all(prefs.parent().unwrap());
    }
}
