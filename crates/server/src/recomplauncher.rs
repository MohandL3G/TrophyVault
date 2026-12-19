//! Public RecompLauncher / RecompStore profile ingestion client and SQLite merge logic.
//!
//! Fetches public player card telemetry from `https://recompstore.com/api/profile.php?a=card&name=<username>`,
//! merges monotonic playtime, last-played timestamps, and achievement totals into `LibraryDatabase`,
//! while strictly preserving Steam and CloudRedirect entries.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use trophyvault_core::storage::{LibraryDatabase, SavedGameEntry};

use crate::security::scrub_url_secrets;
use crate::state::{current_timestamp, SharedState};

const RECOMPLAUNCHER_TIMEOUT_SECS: u64 = 15;
const RECOMPSTORE_MEDIA_ORIGIN: &str = "https://recompstore.com";

#[derive(Debug)]
pub enum RecompLauncherError {
    Http(String),
    NotFound(String),
    RateLimited,
    Parse(String),
    InvalidConfig(String),
}

impl std::fmt::Display for RecompLauncherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RecompLauncherError::Http(msg) => write!(f, "RecompLauncher HTTP error: {}", msg),
            RecompLauncherError::NotFound(msg) => {
                write!(f, "RecompLauncher profile not found: {}", msg)
            }
            RecompLauncherError::RateLimited => {
                write!(f, "RecompLauncher API rate limit (HTTP 429)")
            }
            RecompLauncherError::Parse(msg) => write!(f, "RecompLauncher parse error: {}", msg),
            RecompLauncherError::InvalidConfig(msg) => {
                write!(f, "RecompLauncher configuration error: {}", msg)
            }
        }
    }
}

impl std::error::Error for RecompLauncherError {}

#[derive(Debug, Clone, Deserialize)]
pub struct RecompStoreProfileResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub card: Option<RecompStoreCard>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RecompStoreCard {
    #[serde(default)]
    pub user: Option<RecompStoreUser>,
    #[serde(default)]
    pub stats: Option<RecompStoreStats>,
    #[serde(default)]
    pub showcase: Vec<RecompStoreGame>,
    #[serde(default)]
    pub top_games: Vec<RecompStoreGame>,
    #[serde(default)]
    pub played_games: Vec<RecompStoreGame>,
    #[serde(default)]
    pub games: Vec<RecompStoreGame>,
    #[serde(default)]
    pub recent: Vec<serde_json::Value>,
    #[serde(default)]
    pub playing: Option<RecompStoreGame>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RecompStoreUser {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub since: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RecompStoreStats {
    #[serde(default)]
    pub points: u64,
    #[serde(default)]
    pub score: u64,
    #[serde(default)]
    pub unlocks: u32,
    #[serde(default)]
    pub mastered: u32,
    #[serde(default)]
    pub beaten: u32,
    #[serde(default)]
    pub played: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RecompStoreGame {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub game: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub unlocked: Option<u32>,
    #[serde(default)]
    pub unlocks: Option<u32>,
    #[serde(default)]
    pub achievements: Option<u32>,
    #[serde(default)]
    pub total: Option<u32>,
    #[serde(default)]
    pub mastered: Option<bool>,
    #[serde(default)]
    pub played: Option<u64>,
    #[serde(default)]
    pub secs: Option<u64>,
    #[serde(default)]
    pub last: Option<u64>,
    #[serde(default)]
    pub last_played: Option<u64>,
    #[serde(default)]
    pub mastered_at: Option<u64>,
    #[serde(default)]
    pub at: Option<u64>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub art: Option<String>,
    #[serde(default)]
    pub project_cover: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedRecompGame {
    pub id: String,
    pub name: String,
    pub playtime_minutes: u32,
    pub last_played: Option<u64>,
    pub unlocked: u32,
    pub total: u32,
    pub mastered: bool,
    pub cover_url: Option<String>,
}

fn resolve_media_url(raw: Option<&str>, base_url: &str) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return reqwest::Url::parse(trimmed).ok().map(|_| trimmed.to_string());
    }
    if trimmed.contains(':') {
        // Reject unknown schemes such as javascript:, data:, vbscript:
        return None;
    }
    let origin = if base_url.starts_with("http://") || base_url.starts_with("https://") {
        base_url.trim_end_matches('/')
    } else {
        RECOMPSTORE_MEDIA_ORIGIN
    };
    if trimmed.starts_with('/') {
        Some(format!("{}{}", origin, trimmed))
    } else {
        Some(format!("{}/{}", origin, trimmed))
    }
}

fn normalize_card_game(raw: &RecompStoreGame, media_origin: &str) -> Option<NormalizedRecompGame> {
    let trimmed_id = raw.id.trim();
    let slug = if trimmed_id.is_empty() {
        raw.game.as_deref().unwrap_or("")
    } else {
        trimmed_id
    }
    .trim()
    .to_string();
    if slug.is_empty() {
        return None;
    }

    let name = raw
        .name
        .as_deref()
        .or(raw.title.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&slug)
        .to_string();

    let secs = raw.played.or(raw.secs).unwrap_or(0);
    let playtime_minutes = u32::try_from(secs / 60).unwrap_or(u32::MAX);

    let last_played = raw
        .last_played
        .or(raw.last)
        .or(raw.at)
        .or(raw.mastered_at)
        .filter(|&v| v > 0);

    let unlocked = raw.unlocked.or(raw.unlocks).unwrap_or(0);
    let total = raw.achievements.or(raw.total).unwrap_or(0);
    let mastered = raw.mastered.unwrap_or(false) || (total > 0 && unlocked >= total);

    let cover_url = resolve_media_url(
        raw.cover
            .as_deref()
            .or(raw.project_cover.as_deref())
            .or(raw.art.as_deref())
            .or(raw.icon.as_deref()),
        media_origin,
    );

    Some(NormalizedRecompGame {
        id: slug,
        name,
        playtime_minutes,
        last_played,
        unlocked,
        total,
        mastered,
        cover_url,
    })
}

/// Flattens and deduplicates all game lists present in a RecompStore player card.
pub fn extract_games_from_card(
    card: &RecompStoreCard,
    media_origin: &str,
) -> Vec<NormalizedRecompGame> {
    let mut by_id: HashMap<String, NormalizedRecompGame> = HashMap::new();

    let sources = card
        .showcase
        .iter()
        .chain(card.top_games.iter())
        .chain(card.played_games.iter())
        .chain(card.games.iter())
        .chain(card.playing.iter());

    for raw in sources {
        let Some(item) = normalize_card_game(raw, media_origin) else {
            continue;
        };

        by_id
            .entry(item.id.clone())
            .and_modify(|existing| {
                if existing.name == existing.id && item.name != item.id {
                    existing.name = item.name.clone();
                }
                existing.playtime_minutes = existing.playtime_minutes.max(item.playtime_minutes);
                existing.last_played = match (existing.last_played, item.last_played) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (Some(a), None) => Some(a),
                    (None, b) => b,
                };
                existing.total = existing.total.max(item.total);
                existing.unlocked = existing.unlocked.max(item.unlocked);
                existing.mastered = existing.mastered || item.mastered;
                if existing.cover_url.is_none() {
                    existing.cover_url = item.cover_url.clone();
                }
            })
            .or_insert(item);
    }

    let mut out: Vec<NormalizedRecompGame> = by_id.into_values().collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Async client querying `recompstore.com/api/profile.php`.
#[derive(Clone)]
pub struct RecompLauncherClient {
    http: reqwest::Client,
    base_url: String,
}

impl RecompLauncherClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self, RecompLauncherError> {
        let trimmed = base_url.into().trim().trim_end_matches('/').to_string();
        if trimmed.is_empty() {
            return Err(RecompLauncherError::InvalidConfig(
                "RecompLauncher API base URL cannot be empty".to_string(),
            ));
        }

        let normalized = if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            format!("https://{}", trimmed)
        } else {
            trimmed
        };

        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(RECOMPLAUNCHER_TIMEOUT_SECS))
            .redirect(reqwest::redirect::Policy::limited(3))
            .user_agent(concat!("TrophyVault/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| RecompLauncherError::Http(scrub_url_secrets(&e.without_url().to_string())))?;

        Ok(Self {
            http,
            base_url: normalized,
        })
    }

    /// Fetches the public player card from `GET <base_url>/api/profile.php?a=card&name=<username>`.
    pub async fn fetch_player_card(
        &self,
        username: &str,
    ) -> Result<RecompStoreCard, RecompLauncherError> {
        let clean = username.trim();
        if clean.is_empty() {
            return Err(RecompLauncherError::InvalidConfig(
                "RecompLauncher username cannot be empty".to_string(),
            ));
        }

        let url = format!("{}/api/profile.php", self.base_url);
        let resp = self
            .http
            .get(&url)
            .query(&[("a", "card"), ("name", clean)])
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| RecompLauncherError::Http(scrub_url_secrets(&e.without_url().to_string())))?;

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(RecompLauncherError::NotFound(format!(
                "Profile '{}' not found or private",
                clean
            )));
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(RecompLauncherError::RateLimited);
        }
        if !status.is_success() {
            return Err(RecompLauncherError::Http(format!(
                "GET /api/profile.php returned HTTP {}",
                status
            )));
        }

        let parsed: RecompStoreProfileResponse = resp
            .json()
            .await
            .map_err(|e| RecompLauncherError::Parse(e.to_string()))?;

        if !parsed.ok {
            return Err(RecompLauncherError::NotFound(
                parsed
                    .error
                    .unwrap_or_else(|| format!("Profile '{}' unavailable", clean)),
            ));
        }

        parsed
            .card
            .ok_or_else(|| RecompLauncherError::Parse("Missing 'card' object in response".into()))
    }
}

/// Upserts a normalized RecompLauncher game into `LibraryDatabase` with monotonic high watermarks,
/// strictly preserving Steam and CloudRedirect entries.
pub fn merge_recomplauncher_game_entry(
    db: &mut LibraryDatabase,
    game: &NormalizedRecompGame,
    now: u64,
) -> bool {
    let slug = game.id.trim();
    if slug.is_empty() {
        return false;
    }

    let id = format!("recomp:{}", slug);

    if let Some(existing) = db.games.get(&id) {
        if existing.source == "steam" || existing.source == "cloudredirect" {
            return false;
        }
    }

    let total = game.total;
    let unlocked = if total > 0 {
        game.unlocked.min(total)
    } else {
        game.unlocked
    };
    let pct = if total > 0 {
        ((unlocked as u64 * 100) / total as u64).min(100) as u32
    } else if game.mastered {
        100
    } else {
        0
    };
    let platinum = game.mastered || (total > 0 && unlocked >= total);

    if let Some(existing) = db.games.get_mut(&id) {
        existing.name = game.name.clone();
        existing.platform = "Recomp".to_string();
        existing.source = "recomplauncher".to_string();
        existing.appid = None;

        existing.playtime_minutes = game
            .playtime_minutes
            .max(existing.playtime_minutes)
            .max(existing.base_playtime_minutes);

        existing.last_played = match (game.last_played, existing.last_played.filter(|&t| t > 0)) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, b) => b,
        };

        if total > 0 {
            let final_total = total.max(existing.total);
            let final_unlocked = unlocked.max(existing.unlocked).min(final_total);
            existing.total = final_total;
            existing.unlocked = final_unlocked;
            existing.pct = ((final_unlocked as u64 * 100) / final_total as u64).min(100) as u32;
            existing.platinum = existing.platinum || platinum || final_unlocked >= final_total;
        }

        if let Some(ref cover) = game.cover_url {
            existing.cover_url = Some(cover.clone());
        }

        existing.last_scanned = now;
    } else {
        db.games.insert(
            id.clone(),
            SavedGameEntry {
                id,
                name: game.name.clone(),
                platform: "Recomp".to_string(),
                appid: None,
                unlocked,
                total,
                pct,
                platinum,
                base_playtime_minutes: 0,
                playtime_minutes: game.playtime_minutes,
                last_played: game.last_played,
                source: "recomplauncher".to_string(),
                last_scanned: now,
                cover_url: game.cover_url.clone(),
                trophies: Vec::new(),
            },
        );
    }

    true
}

#[derive(Debug, Clone, Serialize)]
pub struct RecompLauncherSyncReport {
    pub username: String,
    pub games_fetched: usize,
    pub games_upserted: usize,
    pub total_games_in_db: usize,
    pub synced_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RecompLauncherSyncOutcome {
    Started {
        cooldown_secs: u64,
    },
    Completed(RecompLauncherSyncReport),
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

/// Runs a RecompLauncher public profile sync and updates the target user's vault, SQLite, and SSE subscribers.
pub async fn run_recomplauncher_sync(
    state: SharedState,
    user_id: i64,
    force: bool,
) -> RecompLauncherSyncOutcome {
    let (base_url, username, cooldown_secs, cooldown_remaining, sync_flag, sync_lock) = {
        let guard = state.read().await;
        let Some(vault) = guard.vault(user_id) else {
            return RecompLauncherSyncOutcome::NotConfigured {
                message: "User account not found".to_string(),
            };
        };
        let now = current_timestamp();
        let remaining = vault.recomplauncher_cooldown_remaining_secs(now);
        (
            vault.settings.recomplauncher_api_base_url.clone(),
            vault
                .settings
                .recomplauncher_username
                .clone()
                .unwrap_or_default(),
            vault.settings.steam_sync_cooldown_secs,
            remaining,
            Arc::clone(&vault.recomplauncher_sync_in_progress),
            Arc::clone(&vault.recomplauncher_sync_lock),
        )
    };

    let clean_username = username.trim().to_string();
    if clean_username.is_empty() {
        return RecompLauncherSyncOutcome::NotConfigured {
            message: "RecompLauncher username is not configured".to_string(),
        };
    }

    if !force && cooldown_remaining > 0 {
        let last_sync_at = state
            .read()
            .await
            .vault(user_id)
            .and_then(|v| v.last_recomplauncher_sync_at);
        return RecompLauncherSyncOutcome::Cooldown {
            cooldown_remaining_secs: cooldown_remaining,
            cooldown_secs,
            last_sync_at,
        };
    }

    if sync_flag
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return RecompLauncherSyncOutcome::InProgress;
    }
    let _in_progress_guard = SyncInProgressGuard(sync_flag);
    let _sync_mutex_guard = sync_lock.lock().await;

    if !force {
        let guard = state.read().await;
        if let Some(vault) = guard.vault(user_id) {
            let now = current_timestamp();
            let remaining = vault.recomplauncher_cooldown_remaining_secs(now);
            if remaining > 0 {
                return RecompLauncherSyncOutcome::Cooldown {
                    cooldown_remaining_secs: remaining,
                    cooldown_secs,
                    last_sync_at: vault.last_recomplauncher_sync_at,
                };
            }
        }
    }

    let client = match RecompLauncherClient::new(&base_url) {
        Ok(c) => c,
        Err(e) => {
            let msg = e.to_string();
            record_recomplauncher_sync_failure(&state, user_id, &msg).await;
            return RecompLauncherSyncOutcome::Failed { message: msg };
        }
    };

    let card = match client.fetch_player_card(&clean_username).await {
        Ok(c) => c,
        Err(e) => {
            let msg = e.to_string();
            tracing::error!("RecompLauncher profile fetch failed: {}", msg);
            record_recomplauncher_sync_failure(&state, user_id, &msg).await;
            return RecompLauncherSyncOutcome::Failed { message: msg };
        }
    };

    let games = extract_games_from_card(&card, &base_url);
    let now = current_timestamp();
    let games_fetched = games.len();
    let mut games_upserted = 0usize;

    let mut db_to_save = {
        let guard = state.read().await;
        let Some(vault) = guard.vault(user_id) else {
            return RecompLauncherSyncOutcome::Failed {
                message: "User account was removed during sync".to_string(),
            };
        };
        vault.database.clone()
    };

    for game in &games {
        if merge_recomplauncher_game_entry(&mut db_to_save, game, now) {
            games_upserted += 1;
        }
    }

    db_to_save.last_updated = now;
    let total_games_in_db = db_to_save.games.len();

    {
        let guard = state.read().await;
        if let Err(e) = guard.save_user_db_atomic(user_id, &db_to_save) {
            let msg = format!(
                "Failed to save synced RecompLauncher database to SQLite: {}",
                e
            );
            tracing::error!("{}", msg);
            drop(guard);
            record_recomplauncher_sync_failure(&state, user_id, &msg).await;
            return RecompLauncherSyncOutcome::Failed { message: msg };
        }
    }

    let level_info = card
        .stats
        .as_ref()
        .map(|s| format!(" • {} unlocks, {} mastered", s.unlocks, s.mastered))
        .unwrap_or_default();
    let summary_msg = format!(
        "Synced {} RecompLauncher games for {}{}",
        games_upserted, clean_username, level_info
    );

    {
        let mut write_guard = state.write().await;
        let conn_arc = Arc::clone(&write_guard.conn);
        if let Some(vault) = write_guard.vault_mut(user_id) {
            vault.database = db_to_save;
            vault.last_modified = std::time::SystemTime::now();
            vault.last_recomplauncher_sync_at = Some(now);
            vault.last_recomplauncher_sync_status = Some("ok".to_string());
            vault.last_recomplauncher_sync_message = Some(summary_msg.clone());
            if let Err(e) = vault.persist_recomplauncher_sync_metadata(&conn_arc) {
                tracing::warn!("Failed to persist RecompLauncher sync metadata: {}", e);
            }
        }
        write_guard.broadcast_update(user_id);
    }

    tracing::info!("{}", summary_msg);

    RecompLauncherSyncOutcome::Completed(RecompLauncherSyncReport {
        username: clean_username,
        games_fetched,
        games_upserted,
        total_games_in_db,
        synced_at: now,
    })
}

async fn record_recomplauncher_sync_failure(state: &SharedState, user_id: i64, message: &str) {
    let scrubbed = scrub_url_secrets(message);
    let mut write_guard = state.write().await;
    let conn_arc = Arc::clone(&write_guard.conn);
    if let Some(vault) = write_guard.vault_mut(user_id) {
        vault.last_recomplauncher_sync_status = Some("error".to_string());
        vault.last_recomplauncher_sync_message = Some(scrubbed);
        let _ = vault.persist_recomplauncher_sync_metadata(&conn_arc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use trophyvault_core::storage::DatabasePreferences;

    #[test]
    fn test_extract_and_merge_recomplauncher_card_monotonic() {
        let raw_json = r#"{
            "ok": true,
            "card": {
                "user": { "username": "MohandL3G", "avatar": "/media/avatars/test.jpg" },
                "stats": { "points": 250, "score": 400, "unlocks": 12, "mastered": 1, "beaten": 1, "played": 18000 },
                "showcase": [
                    {
                        "id": "zelda64recomp",
                        "name": "Zelda 64: Recompiled",
                        "unlocked": 24,
                        "achievements": 24,
                        "mastered": true,
                        "played": 14400,
                        "mastered_at": 1735000000,
                        "cover": "/media/covers/zelda64.webp"
                    }
                ],
                "played_games": [
                    {
                        "id": "zelda64recomp",
                        "name": "Zelda 64: Recompiled",
                        "played": 18000,
                        "last": 1735000500
                    },
                    {
                        "id": "starship",
                        "name": "Starship (Star Fox 64 PC)",
                        "played": 5400,
                        "last": 1734990000
                    }
                ]
            }
        }"#;

        let parsed: RecompStoreProfileResponse = serde_json::from_str(raw_json).unwrap();
        assert!(parsed.ok);
        let card = parsed.card.unwrap();
        let games = extract_games_from_card(&card, "https://recompstore.com");
        assert_eq!(games.len(), 2);

        let mut db = LibraryDatabase {
            version: 1,
            last_updated: 1000,
            preferences: DatabasePreferences::default(),
            manual_games: Vec::new(),
            games: HashMap::new(),
        };

        for g in &games {
            assert!(merge_recomplauncher_game_entry(&mut db, g, 1735001000));
        }

        let zelda = db.games.get("recomp:zelda64recomp").unwrap();
        assert_eq!(zelda.source, "recomplauncher");
        assert_eq!(zelda.platform, "Recomp");
        assert_eq!(zelda.playtime_minutes, 300); // max(14400, 18000) / 60
        assert_eq!(zelda.last_played, Some(1735000500));
        assert_eq!(zelda.unlocked, 24);
        assert_eq!(zelda.total, 24);
        assert!(zelda.platinum);
        assert_eq!(
            zelda.cover_url.as_deref(),
            Some("https://recompstore.com/media/covers/zelda64.webp")
        );

        let starship = db.games.get("recomp:starship").unwrap();
        assert_eq!(starship.playtime_minutes, 90);
        assert_eq!(starship.total, 0);

        // Regression attempt: lower playtime & older timestamp
        let regressed = NormalizedRecompGame {
            id: "zelda64recomp".to_string(),
            name: "Zelda 64: Recompiled".to_string(),
            playtime_minutes: 60,
            last_played: Some(1700000000),
            unlocked: 5,
            total: 24,
            mastered: false,
            cover_url: None,
        };
        assert!(merge_recomplauncher_game_entry(&mut db, &regressed, 1735002000));
        let zelda_after = db.games.get("recomp:zelda64recomp").unwrap();
        assert_eq!(zelda_after.playtime_minutes, 300);
        assert_eq!(zelda_after.last_played, Some(1735000500));
        assert_eq!(zelda_after.unlocked, 24);
        assert!(zelda_after.platinum);
    }

    #[tokio::test]
    async fn test_recomplauncher_client_queries_profile_card() {
        use axum::{extract::Query, routing::get, Router};

        let router = Router::new().route(
            "/api/profile.php",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                assert_eq!(params.get("a").map(String::as_str), Some("card"));
                if params.get("name").map(String::as_str) != Some("MohandL3G") {
                    return (
                        axum::http::StatusCode::OK,
                        axum::Json(serde_json::json!({ "ok": false, "error": "Not found" })),
                    );
                }
                (
                    axum::http::StatusCode::OK,
                    axum::Json(serde_json::json!({
                        "ok": true,
                        "card": {
                            "user": { "username": "MohandL3G" },
                            "stats": { "unlocks": 3, "mastered": 0, "beaten": 1, "played": 3600 },
                            "top_games": [
                                { "id": "recomp1", "name": "Test Recomp", "unlocked": 3, "achievements": 10, "played": 3600 }
                            ]
                        }
                    })),
                )
            }),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let client = RecompLauncherClient::new(format!("http://{}", addr)).unwrap();
        let card = client.fetch_player_card("MohandL3G").await.unwrap();
        let games = extract_games_from_card(&card, &format!("http://{}", addr));
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, "recomp1");
        assert_eq!(games[0].playtime_minutes, 60);

        let missing = client.fetch_player_card("Nobody").await.unwrap_err();
        assert!(matches!(missing, RecompLauncherError::NotFound(_)));
    }
}
