//! RecompVault API ingestion client and SQLite merge logic.
//!
//! Fetches tracked recomp/decomp games, monotonic playtime, and achievement
//! counts from a self-hosted RecompVault instance (`GET /api/v1/export/trophyvault`),
//! while strictly preserving Steam and manual entries.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use trophyvault_core::storage::{LibraryDatabase, SavedGameEntry};

use crate::state::{current_timestamp, SharedState};

const RECOMPVAULT_REQUEST_TIMEOUT_SECS: u64 = 15;

#[derive(Debug)]
pub enum RecompVaultApiError {
    Http(String),
    Unauthorized(String),
    RateLimited,
    Parse(String),
    InvalidConfig(String),
}

impl std::fmt::Display for RecompVaultApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecompVaultApiError::Http(msg) => write!(f, "RecompVault API HTTP error: {}", msg),
            RecompVaultApiError::Unauthorized(msg) => {
                write!(f, "RecompVault API unauthorized: {}", msg)
            }
            RecompVaultApiError::RateLimited => {
                write!(f, "RecompVault API rate limit (HTTP 429)")
            }
            RecompVaultApiError::Parse(msg) => write!(f, "RecompVault API parse error: {}", msg),
            RecompVaultApiError::InvalidConfig(msg) => {
                write!(f, "RecompVault configuration error: {}", msg)
            }
        }
    }
}

impl std::error::Error for RecompVaultApiError {}

/// Single game item returned by `GET /api/v1/export/trophyvault`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrophyVaultGameItem {
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub playtime_minutes: u64,
    #[serde(default)]
    pub last_played: Option<u64>,
    #[serde(default)]
    pub session_count: u64,
    #[serde(default)]
    pub unlocked: u32,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub cover_url: Option<String>,
}

/// Top-level export payload from `GET /api/v1/export/trophyvault`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrophyVaultExportResponse {
    pub schema_version: u32,
    pub source: String,
    pub exported_at: u64,
    #[serde(default)]
    pub games: Vec<TrophyVaultGameItem>,
}

/// Async client for querying a RecompVault API server.
#[derive(Clone)]
pub struct RecompVaultClient {
    http: reqwest::Client,
    base_url: String,
}

impl RecompVaultClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self, RecompVaultApiError> {
        let trimmed = base_url.into().trim().trim_end_matches('/').to_string();
        if trimmed.is_empty() {
            return Err(RecompVaultApiError::InvalidConfig(
                "RecompVault API URL cannot be empty".to_string(),
            ));
        }

        let normalized = if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            format!("https://{}", trimmed)
        } else {
            trimmed
        };

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(RECOMPVAULT_REQUEST_TIMEOUT_SECS))
            .user_agent(concat!("TrophyVault/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| RecompVaultApiError::Http(e.to_string()))?;

        Ok(Self {
            http,
            base_url: normalized,
        })
    }

    /// Fetches exported TrophyVault games from `GET <base_url>/api/v1/export/trophyvault`.
    pub async fn fetch_trophyvault_export(
        &self,
        api_key: &str,
    ) -> Result<TrophyVaultExportResponse, RecompVaultApiError> {
        let token = api_key.trim();
        if token.is_empty() {
            return Err(RecompVaultApiError::InvalidConfig(
                "RecompVault API key cannot be empty".to_string(),
            ));
        }

        let url = format!("{}/api/v1/export/trophyvault", self.base_url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| RecompVaultApiError::Http(e.to_string()))?;

        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(RecompVaultApiError::Unauthorized(format!(
                "HTTP {}",
                status
            )));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(RecompVaultApiError::RateLimited);
        }
        if !status.is_success() {
            return Err(RecompVaultApiError::Http(format!(
                "GET /api/v1/export/trophyvault returned HTTP {}",
                status
            )));
        }

        resp.json::<TrophyVaultExportResponse>()
            .await
            .map_err(|e| RecompVaultApiError::Parse(e.to_string()))
    }
}

/// Upserts a single RecompVault game into `LibraryDatabase` with monotonic playtime
/// and `last_played`, never overwriting Steam or non-RecompVault entries.
pub fn merge_recompvault_game_entry(
    db: &mut LibraryDatabase,
    game: &TrophyVaultGameItem,
    now: u64,
) -> bool {
    let slug = game.slug.trim();
    if slug.is_empty() {
        return false;
    }

    let id = format!("recompvault:{}", slug);

    if let Some(existing) = db.games.get(&id) {
        if existing.source == "steam" {
            return false;
        }
    }

    let platform = if game.platform.trim().is_empty() {
        "Recomp".to_string()
    } else {
        game.platform.trim().to_string()
    };

    let name = if game.title.trim().is_empty() {
        slug.to_string()
    } else {
        game.title.trim().to_string()
    };

    let incoming_playtime = u32::try_from(game.playtime_minutes).unwrap_or(u32::MAX);
    let incoming_last_played = game.last_played.filter(|&t| t > 0);
    let incoming_cover = game
        .cover_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let total = game.total;
    let unlocked = if total > 0 {
        game.unlocked.min(total)
    } else {
        game.unlocked
    };
    let pct = if total > 0 {
        ((unlocked as u64 * 100) / total as u64).min(100) as u32
    } else {
        0
    };
    let platinum = total > 0 && unlocked >= total;

    if let Some(existing) = db.games.get_mut(&id) {
        existing.name = name;
        existing.platform = platform;
        existing.source = "recompvault".to_string();
        existing.appid = None;

        existing.playtime_minutes = incoming_playtime
            .max(existing.playtime_minutes)
            .max(existing.base_playtime_minutes);

        existing.last_played = match (
            incoming_last_played,
            existing.last_played.filter(|&t| t > 0),
        ) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, b) => b,
        };

        if total > 0 {
            let final_unlocked = unlocked.max(existing.unlocked).min(total);
            existing.total = total;
            existing.unlocked = final_unlocked;
            existing.pct = ((final_unlocked as u64 * 100) / total as u64).min(100) as u32;
            existing.platinum = final_unlocked >= total;
        }

        if let Some(cover) = incoming_cover {
            existing.cover_url = Some(cover);
        }

        existing.last_scanned = now;
    } else {
        db.games.insert(
            id.clone(),
            SavedGameEntry {
                id,
                name,
                platform,
                appid: None,
                unlocked,
                total,
                pct,
                platinum,
                base_playtime_minutes: 0,
                playtime_minutes: incoming_playtime,
                last_played: incoming_last_played,
                source: "recompvault".to_string(),
                last_scanned: now,
                cover_url: incoming_cover,
                trophies: Vec::new(),
            },
        );
    }

    true
}

#[derive(Debug, Clone, Serialize)]
pub struct RecompVaultSyncReport {
    pub games_fetched: usize,
    pub games_upserted: usize,
    pub total_games_in_db: usize,
    pub synced_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RecompVaultSyncOutcome {
    Started {
        cooldown_secs: u64,
    },
    Completed(RecompVaultSyncReport),
    Cooldown {
        cooldown_remaining_secs: u64,
        cooldown_secs: u64,
        last_sync_at: Option<u64>,
    },
    InProgress,
    NotConfigured {
        message: String,
    },
    Failed {
        message: String,
    },
}

struct SyncInProgressGuard(Arc<std::sync::atomic::AtomicBool>);

impl Drop for SyncInProgressGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Runs a RecompVault API sync and updates `AppState`, SQLite (`games`, `metadata`),
/// and broadcasts SSE update notifications.
pub async fn run_recompvault_sync(state: SharedState, force: bool) -> RecompVaultSyncOutcome {
    let (
        api_url,
        api_key,
        cooldown_secs,
        cooldown_remaining,
        sync_flag,
        sync_lock,
    ) = {
        let guard = state.read().await;
        let now = current_timestamp();
        let remaining = guard.recompvault_cooldown_remaining_secs(now);
        (
            guard.settings.recompvault_api_url.clone().unwrap_or_default(),
            guard.settings.recompvault_api_key.clone().unwrap_or_default(),
            guard.settings.steam_sync_cooldown_secs,
            remaining,
            Arc::clone(&guard.recompvault_sync_in_progress),
            Arc::clone(&guard.recompvault_sync_lock),
        )
    };

    if api_url.trim().is_empty() || api_key.trim().is_empty() {
        return RecompVaultSyncOutcome::NotConfigured {
            message: "RecompVault API URL or API key is not configured".to_string(),
        };
    }

    if !force && cooldown_remaining > 0 {
        let last_sync_at = state.read().await.last_recompvault_sync_at;
        return RecompVaultSyncOutcome::Cooldown {
            cooldown_remaining_secs: cooldown_remaining,
            cooldown_secs,
            last_sync_at,
        };
    }

    if sync_flag
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return RecompVaultSyncOutcome::InProgress;
    }
    let _in_progress_guard = SyncInProgressGuard(sync_flag);
    let _sync_mutex_guard = sync_lock.lock().await;

    if !force {
        let now = current_timestamp();
        let remaining = state.read().await.recompvault_cooldown_remaining_secs(now);
        if remaining > 0 {
            let last_sync_at = state.read().await.last_recompvault_sync_at;
            return RecompVaultSyncOutcome::Cooldown {
                cooldown_remaining_secs: remaining,
                cooldown_secs,
                last_sync_at,
            };
        }
    }

    let client = match RecompVaultClient::new(&api_url) {
        Ok(c) => c,
        Err(e) => {
            let msg = e.to_string();
            record_recompvault_sync_failure(&state, &msg).await;
            return RecompVaultSyncOutcome::Failed { message: msg };
        }
    };

    let export = match client.fetch_trophyvault_export(&api_key).await {
        Ok(data) => data,
        Err(e) => {
            let msg = e.to_string();
            tracing::error!("RecompVault export fetch failed: {}", msg);
            record_recompvault_sync_failure(&state, &msg).await;
            return RecompVaultSyncOutcome::Failed { message: msg };
        }
    };

    let now = current_timestamp();
    let games_fetched = export.games.len();
    let mut games_upserted = 0usize;

    let mut db_to_save = {
        let guard = state.read().await;
        guard.database.clone()
    };

    for game in &export.games {
        if merge_recompvault_game_entry(&mut db_to_save, game, now) {
            games_upserted += 1;
        }
    }

    db_to_save.last_updated = now;
    let total_games_in_db = db_to_save.games.len();

    {
        let guard = state.read().await;
        if let Err(e) = guard.save_db_atomic(&db_to_save) {
            let msg = format!("Failed to save synced RecompVault database to SQLite: {}", e);
            tracing::error!("{}", msg);
            drop(guard);
            record_recompvault_sync_failure(&state, &msg).await;
            return RecompVaultSyncOutcome::Failed { message: msg };
        }
    }

    let summary_msg = format!(
        "Synced {} RecompVault games (schema v{})",
        games_upserted, export.schema_version
    );

    {
        let mut write_guard = state.write().await;
        write_guard.database = db_to_save;
        write_guard.last_modified = std::time::SystemTime::now();
        write_guard.last_recompvault_sync_at = Some(now);
        write_guard.last_recompvault_sync_status = Some("ok".to_string());
        write_guard.last_recompvault_sync_message = Some(summary_msg.clone());
        if let Err(e) = write_guard.persist_recompvault_sync_metadata() {
            tracing::warn!("Failed to persist RecompVault sync metadata: {}", e);
        }
        write_guard.broadcast_update();
    }

    tracing::info!("{}", summary_msg);

    RecompVaultSyncOutcome::Completed(RecompVaultSyncReport {
        games_fetched,
        games_upserted,
        total_games_in_db,
        synced_at: now,
    })
}

async fn record_recompvault_sync_failure(state: &SharedState, message: &str) {
    let mut write_guard = state.write().await;
    write_guard.last_recompvault_sync_status = Some("error".to_string());
    write_guard.last_recompvault_sync_message = Some(message.to_string());
    let _ = write_guard.persist_recompvault_sync_metadata();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use trophyvault_core::storage::DatabasePreferences;

    #[test]
    fn test_deserialize_trophyvault_export_contract() {
        let json = r#"{
            "schema_version": 1,
            "source": "recompvault",
            "exported_at": 1735000000,
            "games": [
                {
                    "slug": "majoras-mask-recomp",
                    "title": "Zelda 64: Recompiled - Majora's Mask",
                    "platform": "N64 Recomp",
                    "playtime_minutes": 420,
                    "last_played": 1734999000,
                    "session_count": 7,
                    "unlocked": 12,
                    "total": 24,
                    "cover_url": "https://cdn.example.com/mm.png"
                },
                {
                    "slug": "unleashed-recompiled",
                    "title": "Sonic Unleashed Recompiled",
                    "platform": "",
                    "playtime_minutes": 90,
                    "last_played": null,
                    "session_count": 2,
                    "unlocked": 0,
                    "total": 0,
                    "cover_url": null
                }
            ]
        }"#;

        let parsed: TrophyVaultExportResponse = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.schema_version, 1);
        assert_eq!(parsed.source, "recompvault");
        assert_eq!(parsed.exported_at, 1735000000);
        assert_eq!(parsed.games.len(), 2);
        assert_eq!(parsed.games[0].slug, "majoras-mask-recomp");
        assert_eq!(parsed.games[0].playtime_minutes, 420);
        assert_eq!(
            parsed.games[0].cover_url.as_deref(),
            Some("https://cdn.example.com/mm.png")
        );
        assert_eq!(parsed.games[1].last_played, None);
    }

    #[test]
    fn test_merge_recompvault_monotonic_and_preserves_steam() {
        let mut db = LibraryDatabase {
            version: 1,
            last_updated: 1000,
            preferences: DatabasePreferences::default(),
            manual_games: Vec::new(),
            games: HashMap::new(),
        };

        // Existing Steam game
        db.games.insert(
            "374320".to_string(),
            SavedGameEntry {
                id: "374320".to_string(),
                name: "DARK SOULS III".to_string(),
                platform: "Steam".to_string(),
                appid: Some("374320".to_string()),
                unlocked: 43,
                total: 43,
                pct: 100,
                platinum: true,
                base_playtime_minutes: 0,
                playtime_minutes: 5400,
                last_played: Some(1730000000),
                source: "steam".to_string(),
                last_scanned: 1730000000,
                cover_url: None,
                trophies: Vec::new(),
            },
        );

        let item1 = TrophyVaultGameItem {
            slug: "bloodborne-shadps4".to_string(),
            title: "Bloodborne".to_string(),
            platform: "PS4".to_string(),
            playtime_minutes: 600,
            last_played: Some(1735000500),
            session_count: 10,
            unlocked: 34,
            total: 34,
            cover_url: Some("https://cdn.example.com/bb.jpg".to_string()),
        };
        let item2 = TrophyVaultGameItem {
            slug: "starfox-recomp".to_string(),
            title: "Star Fox 64 Recompiled".to_string(),
            platform: "   ".to_string(),
            playtime_minutes: 120,
            last_played: None,
            session_count: 1,
            unlocked: 0,
            total: 0,
            cover_url: None,
        };

        assert!(merge_recompvault_game_entry(&mut db, &item1, 1735001000));
        assert!(merge_recompvault_game_entry(&mut db, &item2, 1735001000));

        let bb = db.games.get("recompvault:bloodborne-shadps4").unwrap();
        assert_eq!(bb.source, "recompvault");
        assert_eq!(bb.platform, "PS4");
        assert_eq!(bb.appid, None);
        assert_eq!(bb.playtime_minutes, 600);
        assert_eq!(bb.last_played, Some(1735000500));
        assert_eq!(bb.pct, 100);
        assert!(bb.platinum);
        assert_eq!(
            bb.cover_url.as_deref(),
            Some("https://cdn.example.com/bb.jpg")
        );

        let sf = db.games.get("recompvault:starfox-recomp").unwrap();
        assert_eq!(sf.platform, "Recomp");
        assert_eq!(sf.source, "recompvault");
        assert_eq!(sf.appid, None);

        // Regression attempt: lower playtime, older last_played, and None cover_url
        let regressed = TrophyVaultGameItem {
            slug: "bloodborne-shadps4".to_string(),
            title: "Bloodborne".to_string(),
            platform: "PS4".to_string(),
            playtime_minutes: 150,
            last_played: Some(1730000000),
            session_count: 2,
            unlocked: 10,
            total: 34,
            cover_url: None,
        };
        assert!(merge_recompvault_game_entry(&mut db, &regressed, 1735002000));

        let bb_after = db.games.get("recompvault:bloodborne-shadps4").unwrap();
        assert_eq!(bb_after.playtime_minutes, 600);
        assert_eq!(bb_after.last_played, Some(1735000500));
        assert_eq!(bb_after.unlocked, 34);
        assert_eq!(
            bb_after.cover_url.as_deref(),
            Some("https://cdn.example.com/bb.jpg")
        );

        // Steam entry untouched
        let ds3 = db.games.get("374320").unwrap();
        assert_eq!(ds3.source, "steam");
        assert_eq!(ds3.playtime_minutes, 5400);
    }

    #[tokio::test]
    async fn test_recompvault_client_sends_bearer_token() {
        use axum::{http::HeaderMap, routing::get, Router};

        let mock_router = Router::new().route(
            "/api/v1/export/trophyvault",
            get(|headers: HeaderMap| async move {
                let auth = headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if auth != "Bearer rv-test-token" {
                    return (
                        axum::http::StatusCode::UNAUTHORIZED,
                        axum::Json(serde_json::json!({ "error": "unauthorized" })),
                    );
                }
                (
                    axum::http::StatusCode::OK,
                    axum::Json(serde_json::json!({
                        "schema_version": 1,
                        "source": "recompvault",
                        "exported_at": 1735000000,
                        "games": [
                            {
                                "slug": "zelda-oot-recomp",
                                "title": "Ocarina of Time Recompiled",
                                "platform": "N64",
                                "playtime_minutes": 180,
                                "last_played": 1734990000,
                                "session_count": 3,
                                "unlocked": 5,
                                "total": 10,
                                "cover_url": null
                            }
                        ]
                    })),
                )
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, mock_router).await;
        });

        let client = RecompVaultClient::new(format!("http://{}", addr)).unwrap();

        let err = client.fetch_trophyvault_export("wrong-key").await.unwrap_err();
        assert!(matches!(err, RecompVaultApiError::Unauthorized(_)));

        let ok = client.fetch_trophyvault_export("rv-test-token").await.unwrap();
        assert_eq!(ok.games.len(), 1);
        assert_eq!(ok.games[0].slug, "zelda-oot-recomp");
    }
}
