//! Security helpers: constant-time secret comparison, URL/input validation,
//! secret scrubbing, image magic-byte checks, and failed-auth rate limiting.

use axum::http::HeaderMap;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_RATE_LIMIT_KEYS: usize = 1024;
const AUTH_WINDOW: Duration = Duration::from_secs(300); // 5 minutes
const AUTH_MAX_FAILURES: usize = 10;

/// Compares two secret strings in constant time by hashing both to fixed-length
/// SHA-256 digests so neither contents nor lengths are leaked via timing.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let mut ha = Sha256::new();
    ha.update(a.as_bytes());
    let da = ha.finalize();

    let mut hb = Sha256::new();
    hb.update(b.as_bytes());
    let db = hb.finalize();

    let mut diff: u8 = 0;
    for (x, y) in da.iter().zip(db.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Scrubs likely secrets (query params like `key=...`, `token=...`, and `Bearer ...`
/// headers/tokens) from error or status messages before logging or persisting.
pub fn scrub_url_secrets(input: &str) -> String {
    let mut out = input.to_string();

    for param in [
        "key=",
        "api_key=",
        "apikey=",
        "access_key=",
        "secret_key=",
        "token=",
        "password=",
        "Credential=",
        "Signature=",
    ] {
        let mut start = 0usize;
        while let Some(rel) = out[start..].to_ascii_lowercase().find(&param.to_ascii_lowercase()) {
            let val_start = start + rel + param.len();
            let val_end = out[val_start..]
                .find(|c: char| {
                    c == '&' || c == ' ' || c == '"' || c == '\'' || c == ')' || c == ']' || c == ',' || c == '\n' || c == '\r'
                })
                .map(|off| val_start + off)
                .unwrap_or(out.len());
            if val_end > val_start {
                out.replace_range(val_start..val_end, "[REDACTED]");
                start = val_start + "[REDACTED]".len();
            } else {
                start = val_end;
            }
        }
    }

    // Scrub Bearer <token>
    let mut search_from = 0usize;
    while let Some(rel) = out[search_from..].to_ascii_lowercase().find("bearer ") {
        let val_start = search_from + rel + "bearer ".len();
        let val_end = out[val_start..]
            .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == ')')
            .map(|off| val_start + off)
            .unwrap_or(out.len());
        if val_end > val_start {
            out.replace_range(val_start..val_end, "[REDACTED]");
            search_from = val_start + "[REDACTED]".len();
        } else {
            search_from = val_end;
        }
    }

    out
}

/// Validates a user-facing HTTP/HTTPS URL (e.g. external profile links).
/// Rejects `javascript:`, `data:`, `vbscript:`, file schemes, and embedded credentials.
pub fn validate_http_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL must not be empty".to_string());
    }
    if trimmed.len() > 2048 {
        return Err("URL exceeds maximum length of 2048 characters".to_string());
    }

    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "Invalid URL format".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("URL must use http:// or https:// scheme".to_string());
    }
    if parsed.host_str().is_none() {
        return Err("URL must include a valid host".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("URL must not contain embedded credentials".to_string());
    }

    Ok(trimmed.to_string())
}

/// Validates an S3 endpoint URL (allows RFC 1918 LAN IPs like `http://192.168.0.100:9000`
/// and loopback for local tests, while blocking cloud metadata IPs, link-local ranges,
/// unspecified addresses, embedded credentials, query strings, and fragments).
pub fn validate_s3_endpoint(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("S3 endpoint must not be empty".to_string());
    }
    if trimmed.len() > 1024 {
        return Err("S3 endpoint exceeds maximum length".to_string());
    }

    let parsed = reqwest::Url::parse(trimmed).map_err(|_| "Invalid S3 endpoint URL".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("S3 endpoint must start with http:// or https://".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("S3 endpoint must not contain embedded credentials".to_string());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("S3 endpoint must not contain query parameters or fragments".to_string());
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| "S3 endpoint must include a valid host".to_string())?;
    let host_lower = host.trim_matches(['[', ']']).to_ascii_lowercase();

    if host_lower == "metadata.google.internal"
        || host_lower == "metadata.goog"
        || host_lower.ends_with(".metadata.google.internal")
    {
        return Err("S3 endpoint host is not allowed".to_string());
    }

    if let Ok(ip) = host_lower.parse::<IpAddr>() {
        let blocked = match ip {
            IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_multicast(),
            IpAddr::V6(v6) => {
                let seg0 = v6.segments()[0];
                let is_link_local = (seg0 & 0xffc0) == 0xfe80;
                is_link_local || v6.is_unspecified() || v6.is_multicast()
            }
        };
        if blocked {
            return Err("S3 endpoint IP address range is not allowed".to_string());
        }
    }

    Ok(trimmed.to_string())
}

/// Validates an S3 bucket name to prevent path traversal or injection in S3 request paths.
pub fn validate_s3_bucket(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() || trimmed.len() > 63 {
        return Err("S3 bucket name must be between 1 and 63 characters".to_string());
    }
    if trimmed.contains("..") {
        return Err("S3 bucket name must not contain '..'".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return Err("S3 bucket name contains invalid characters".to_string());
    }
    Ok(trimmed.to_string())
}

/// Validates a numeric Steam ID (32-bit Account ID or 64-bit SteamID64).
pub fn validate_numeric_id(raw: &str, label: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 20 || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("Invalid {}: must be numeric digits only", label));
    }
    Ok(trimmed.to_string())
}

/// Validates avatar upload bytes strictly by image magic bytes (PNG, JPEG, WebP).
pub fn validate_image_magic_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    None
}

/// Truncates a string to at most `max_chars` Unicode scalar values.
pub fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Sanitizes sync status messages returned on unauthenticated `GET /api/settings`.
/// Error messages are replaced with a generic notice so internal hosts/errors never leak.
pub fn sanitize_public_sync_message(status: Option<&str>, message: Option<&str>) -> Option<String> {
    if status.map(|s| s.eq_ignore_ascii_case("error")).unwrap_or(false) {
        return Some("Sync failed (admin authentication required for details)".to_string());
    }
    message.map(scrub_url_secrets)
}

/// Extracts a rate-limit key from peer address and proxy `X-Real-IP` header.
/// Only trusts `X-Real-IP` when the direct TCP peer is loopback or RFC 1918 private.
pub fn extract_client_key(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let trust_proxy = peer
        .map(|addr| match addr.ip() {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
            IpAddr::V6(v6) => v6.is_loopback(),
        })
        .unwrap_or(true);

    if trust_proxy {
        if let Some(real_ip) = headers
            .get("x-real-ip")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| s.parse::<IpAddr>().is_ok())
        {
            return real_ip.to_string();
        }
    }

    peer.map(|addr| addr.ip().to_string())
        .unwrap_or_else(|| "global".to_string())
}

/// Lightweight sliding-window rate limiter for failed authentication attempts.
#[derive(Default)]
pub struct AuthRateLimiter {
    failures: Mutex<HashMap<String, Vec<Instant>>>,
}

impl AuthRateLimiter {
    pub fn new() -> Self {
        Self {
            failures: Mutex::new(HashMap::new()),
        }
    }

    /// Returns `Some(retry_after_secs)` if the client is currently locked out.
    pub fn check_blocked(&self, key: &str) -> Option<u64> {
        let now = Instant::now();
        let mut map = self.failures.lock().ok()?;
        let timestamps = map.get_mut(key)?;
        timestamps.retain(|&t| now.saturating_duration_since(t) < AUTH_WINDOW);
        if timestamps.is_empty() {
            map.remove(key);
            return None;
        }
        if timestamps.len() >= AUTH_MAX_FAILURES {
            let oldest = timestamps[0];
            let elapsed = now.saturating_duration_since(oldest);
            let retry = AUTH_WINDOW.saturating_sub(elapsed).as_secs().max(1);
            return Some(retry);
        }
        None
    }

    /// Records a failed authentication attempt for the client key.
    pub fn record_failure(&self, key: &str) {
        let now = Instant::now();
        let Ok(mut map) = self.failures.lock() else {
            return;
        };

        if map.len() >= MAX_RATE_LIMIT_KEYS && !map.contains_key(key) {
            map.retain(|_, ts| {
                ts.retain(|&t| now.saturating_duration_since(t) < AUTH_WINDOW);
                !ts.is_empty()
            });
            if map.len() >= MAX_RATE_LIMIT_KEYS {
                // Evict an arbitrary key to keep memory strictly bounded
                if let Some(oldest_key) = map.keys().next().cloned() {
                    map.remove(&oldest_key);
                }
            }
        }

        let entry = map.entry(key.to_string()).or_default();
        entry.retain(|&t| now.saturating_duration_since(t) < AUTH_WINDOW);
        entry.push(now);
    }

    /// Clears recorded failures after a successful authentication.
    pub fn record_success(&self, key: &str) {
        if let Ok(mut map) = self.failures.lock() {
            map.remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constant_time_eq() {
        assert!(constant_time_eq("secret-123", "secret-123"));
        assert!(!constant_time_eq("secret-123", "secret-124"));
        assert!(!constant_time_eq("short", "much-longer-secret"));
        assert!(constant_time_eq("", ""));
    }

    #[test]
    fn test_scrub_url_secrets() {
        let raw = "error sending request for url (https://api.steampowered.com/foo?key=ABCDEF123456&steamid=765)";
        let scrubbed = scrub_url_secrets(raw);
        assert!(!scrubbed.contains("ABCDEF123456"));
        assert!(scrubbed.contains("key=[REDACTED]"));
        assert!(scrubbed.contains("steamid=765"));

        let bearer = "Authorization: Bearer super-secret-token failed";
        let scrubbed_b = scrub_url_secrets(bearer);
        assert!(!scrubbed_b.contains("super-secret-token"));
        assert!(scrubbed_b.contains("Bearer [REDACTED]"));
    }

    #[test]
    fn test_validate_http_url() {
        assert!(validate_http_url("https://steamcommunity.com/profiles/123").is_ok());
        assert!(validate_http_url("http://example.com/path").is_ok());
        assert!(validate_http_url("javascript:alert(1)").is_err());
        assert!(validate_http_url("data:text/html,<script>alert(1)</script>").is_err());
        assert!(validate_http_url("https://user:pass@example.com").is_err());
    }

    #[test]
    fn test_validate_s3_endpoint() {
        assert!(validate_s3_endpoint("http://192.168.0.100:9000").is_ok());
        assert!(validate_s3_endpoint("https://s3.example.com/prefix").is_ok());
        assert!(validate_s3_endpoint("http://127.0.0.1:9000").is_ok());
        assert!(validate_s3_endpoint("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_s3_endpoint("http://metadata.google.internal").is_err());
        assert!(validate_s3_endpoint("http://user:pass@192.168.0.100:9000").is_err());
        assert!(validate_s3_endpoint("http://192.168.0.100:9000?foo=bar").is_err());
        assert!(validate_s3_endpoint("file:///etc/passwd").is_err());
    }

    #[test]
    fn test_validate_s3_bucket() {
        assert!(validate_s3_bucket("cloudredirect").is_ok());
        assert!(validate_s3_bucket("my-bucket_01.data").is_ok());
        assert!(validate_s3_bucket("../other").is_err());
        assert!(validate_s3_bucket("bucket/sub").is_err());
        assert!(validate_s3_bucket("").is_err());
    }

    #[test]
    fn test_validate_image_magic_bytes() {
        assert_eq!(
            validate_image_magic_bytes(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00]),
            Some("image/png")
        );
        assert_eq!(
            validate_image_magic_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some("image/jpeg")
        );
        assert_eq!(
            validate_image_magic_bytes(b"RIFF\x00\x00\x00\x00WEBP"),
            Some("image/webp")
        );
        assert_eq!(validate_image_magic_bytes(b"<svg></svg>"), None);
        assert_eq!(validate_image_magic_bytes(b"<html></html>"), None);
    }

    #[test]
    fn test_auth_rate_limiter() {
        let limiter = AuthRateLimiter::new();
        assert!(limiter.check_blocked("1.2.3.4").is_none());
        for _ in 0..9 {
            limiter.record_failure("1.2.3.4");
            assert!(limiter.check_blocked("1.2.3.4").is_none());
        }
        limiter.record_failure("1.2.3.4");
        assert!(limiter.check_blocked("1.2.3.4").is_some());
        assert!(limiter.check_blocked("5.6.7.8").is_none());
        limiter.record_success("1.2.3.4");
        assert!(limiter.check_blocked("1.2.3.4").is_none());
    }
}
