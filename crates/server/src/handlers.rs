use axum::{
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::hash_map::DefaultHasher;
use std::convert::Infallible;
use std::hash::{Hash, Hasher};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use trophyvault_core::db::update_user_avatar_filename;
use trophyvault_core::generator::{
    generate_overall_passport_svg, generate_single_game_passport_svg, PassportOptions,
    PassportTheme,
};
use trophyvault_core::storage::{database_to_achievements_data, LibraryDatabase};

use crate::auth::{json_error, peer_from_ext, require_authenticated_user, require_session_user};
use crate::badge::generate_badge_svg;
use crate::cloudredirect::{run_cloudredirect_sync, CloudRedirectSyncOutcome};
use crate::recomplauncher::{run_recomplauncher_sync, RecompLauncherSyncOutcome};
use crate::security::{
    sanitize_public_sync_message, truncate_chars, validate_http_url, validate_image_magic_bytes,
    validate_numeric_id, validate_s3_bucket, validate_s3_endpoint_with_policy,
};
use crate::state::{current_timestamp, AppState, SharedState, UserVault};
use crate::steam::{run_steam_sync, SteamSyncOutcome};

/// Query parameters for /api/sync endpoint.
#[derive(Debug, Default, Deserialize)]
pub struct SyncQuery {
    pub mode: Option<String>,
}

/// Optional username filter on public showcase endpoints (`/api/stats?user=alice`).
#[derive(Debug, Default, Deserialize)]
pub struct UserTargetQuery {
    pub user: Option<String>,
}

/// Query parameters for /api/sync/{steam,recomplauncher,cloudredirect}.
#[derive(Debug, Default, Deserialize)]
pub struct SteamSyncQuery {
    pub force: Option<bool>,
    pub wait: Option<bool>,
    pub user: Option<String>,
}

/// Public profile settings payload.
#[derive(Debug, Serialize)]
pub struct ProfileSettingsStatus {
    pub username: String,
    pub slogan: String,
    pub has_avatar: bool,
    pub steam_profile_url: String,
    pub recomplauncher_profile_url: String,
}

/// Sanitized Steam settings & sync status payload.
#[derive(Debug, Serialize)]
pub struct SteamSettingsStatus {
    pub api_key_configured: bool,
    pub steam_id: String,
    pub cooldown_secs: u64,
    pub persona_name: Option<String>,
    pub avatar_url: Option<String>,
    pub last_sync_at: Option<u64>,
    pub last_sync_status: Option<String>,
    pub last_sync_message: Option<String>,
    pub sync_in_progress: bool,
    pub cooldown_remaining_secs: u64,
}

/// Sanitized RecompLauncher settings & sync status payload.
#[derive(Debug, Serialize)]
pub struct RecompLauncherSettingsStatus {
    pub configured: bool,
    pub username: String,
    pub last_sync_at: Option<u64>,
    pub last_sync_status: Option<String>,
    pub last_sync_message: Option<String>,
    pub sync_in_progress: bool,
    pub cooldown_remaining_secs: u64,
}

/// Sanitized CloudRedirect RustFS S3 settings & sync status payload.
#[derive(Debug, Serialize)]
pub struct CloudRedirectSettingsStatus {
    pub configured: bool,
    pub endpoint: String,
    pub bucket: String,
    pub account_id: String,
    pub access_key_configured: bool,
    pub secret_key_configured: bool,
    pub last_sync_at: Option<u64>,
    pub last_sync_status: Option<String>,
    pub last_sync_message: Option<String>,
    pub sync_in_progress: bool,
    pub cooldown_remaining_secs: u64,
}

/// Combined Website Settings response for GET/PUT /api/settings.
#[derive(Debug, Serialize)]
pub struct SettingsStatusResponse {
    pub owner_username: String,
    pub allow_lan_s3: bool,
    pub profile: ProfileSettingsStatus,
    pub steam: SteamSettingsStatus,
    pub recomplauncher: RecompLauncherSettingsStatus,
    pub cloudredirect: CloudRedirectSettingsStatus,
}

/// Authenticated user update payload for PUT/POST /api/settings.
#[derive(Debug, Default, Deserialize)]
pub struct UpdateSettingsRequest {
    pub username: Option<String>,
    pub slogan: Option<String>,
    pub steam_profile_url: Option<String>,
    pub recomplauncher_profile_url: Option<String>,
    pub steam_api_key: Option<String>,
    pub clear_steam_api_key: Option<bool>,
    pub steam_id: Option<String>,
    pub steam_sync_cooldown_secs: Option<u64>,
    pub recomplauncher_username: Option<String>,
    pub cloudredirect_s3_endpoint: Option<String>,
    pub cloudredirect_s3_bucket: Option<String>,
    pub cloudredirect_account_id: Option<String>,
    pub cloudredirect_s3_access_key: Option<String>,
    pub cloudredirect_s3_secret_key: Option<String>,
    pub clear_cloudredirect_s3_keys: Option<bool>,
}

/// Query parameters for /api/passport.svg.
#[derive(Debug, Default, Deserialize)]
pub struct PassportQuery {
    pub theme: Option<String>,
    pub mode: Option<String>,
    pub appid: Option<String>,
    pub title: Option<String>,
    pub username: Option<String>,
    pub user: Option<String>,
}

/// Query parameters for /api/badge.svg.
#[derive(Debug, Default, Deserialize)]
pub struct BadgeQuery {
    pub theme: Option<String>,
    pub username: Option<String>,
    pub user: Option<String>,
}

/// External profile links returned with `/api/stats` and `/api/profile`.
#[derive(Debug, Serialize)]
pub struct ProfileLinksSummary {
    pub steam_url: String,
    pub recomplauncher_url: String,
}

/// JSON library summary returned by /api/stats and /api/u/{username}/stats.
#[derive(Debug, Serialize)]
pub struct LibraryStatsSummary {
    pub account_username: String,
    pub username: String,
    pub slogan: String,
    pub title: String,
    pub theme: String,
    pub total_games: usize,
    pub perfect_games: u32,
    pub in_progress_games: u32,
    pub not_started_games: u32,
    pub total_achievements: u32,
    pub unlocked_achievements: u32,
    pub locked_achievements: u32,
    pub completion_rate: f64,
    pub ovr_score: u32,
    pub total_playtime_minutes: u64,
    pub total_playtime_formatted: String,
    pub last_updated: u64,
    pub has_avatar: bool,
    pub links: ProfileLinksSummary,
}

/// JSON game item returned by /api/games and /api/u/{username}/games.
#[derive(Debug, Serialize)]
pub struct GameSummaryItem {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub appid: Option<String>,
    pub unlocked: u32,
    pub total: u32,
    pub pct: u32,
    pub platinum: bool,
    pub playtime_minutes: u32,
    pub playtime_formatted: String,
    pub last_played: Option<u64>,
    pub source: String,
    pub last_scanned: u64,
    pub cover_url: Option<String>,
}

/// JSON game detail including trophies returned by /api/games/{id}.
#[derive(Debug, Serialize)]
pub struct SingleGameDetailResponse {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub appid: Option<String>,
    pub unlocked: u32,
    pub total: u32,
    pub pct: u32,
    pub platinum: bool,
    pub playtime_minutes: u32,
    pub playtime_formatted: String,
    pub last_played: Option<u64>,
    pub source: String,
    pub last_scanned: u64,
    pub cover_url: Option<String>,
    pub trophies: Vec<trophyvault_core::storage::SavedTrophy>,
}

fn format_playtime(minutes: u64) -> String {
    let hours = minutes / 60;
    let mins = minutes % 60;
    format!("{}h {}m", hours, mins)
}

fn make_svg_response(svg_content: String) -> Response {
    let mut hasher = DefaultHasher::new();
    svg_content.hash(&mut hasher);
    let etag = format!("W/\"{:016x}\"", hasher.finish());

    let mut res = svg_content.into_response();
    let headers = res.headers_mut();

    headers.insert(
        header::CONTENT_TYPE,
        "image/svg+xml; charset=utf-8".parse().unwrap(),
    );
    headers.insert(
        header::CACHE_CONTROL,
        "no-cache, no-store, must-revalidate, max-age=0, s-maxage=0"
            .parse()
            .unwrap(),
    );
    headers.insert(header::PRAGMA, "no-cache".parse().unwrap());
    headers.insert(header::EXPIRES, "0".parse().unwrap());
    headers.insert(header::ETAG, etag.parse().unwrap());

    res
}

fn empty_library_db() -> LibraryDatabase {
    LibraryDatabase {
        version: 1,
        last_updated: 0,
        preferences: trophyvault_core::storage::DatabasePreferences::default(),
        manual_games: Vec::new(),
        games: std::collections::HashMap::new(),
    }
}

fn empty_stats_summary() -> LibraryStatsSummary {
    LibraryStatsSummary {
        account_username: String::new(),
        username: "TrophyVault".to_string(),
        slogan: String::new(),
        title: "Trophy Hunter".to_string(),
        theme: "blue".to_string(),
        total_games: 0,
        perfect_games: 0,
        in_progress_games: 0,
        not_started_games: 0,
        total_achievements: 0,
        unlocked_achievements: 0,
        locked_achievements: 0,
        completion_rate: 0.0,
        ovr_score: 0,
        total_playtime_minutes: 0,
        total_playtime_formatted: "0h 0m".to_string(),
        last_updated: 0,
        has_avatar: false,
        links: ProfileLinksSummary {
            steam_url: String::new(),
            recomplauncher_url: String::new(),
        },
    }
}

fn resolve_target_user_or_not_found(
    state: &AppState,
    requested_user: Option<&str>,
) -> Result<Option<i64>, (StatusCode, Json<serde_json::Value>)> {
    if let Some(req) = requested_user.map(str::trim).filter(|s| !s.is_empty()) {
        return state
            .resolve_public_user_id(Some(req))
            .map(Some)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, &format!("User '{}' not found", req)));
    }
    Ok(state.resolve_public_user_id(None))
}

fn resolve_avatar_path_for_vault(state: &AppState, vault: &UserVault) -> Option<std::path::PathBuf> {
    state.user_avatar_path(vault.user.id).or_else(|| {
        if vault.user.username.eq_ignore_ascii_case(&state.server_settings.default_username)
            && state.legacy_avatar_path.exists()
        {
            Some(state.legacy_avatar_path.clone())
        } else {
            None
        }
    })
}

/// GET /api/health
pub async fn health_handler() -> Json<serde_json::Value> {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

/// POST /api/sync
///
/// Synchronizes library database from desktop/CLI client into the authenticated user's vault.
pub async fn sync_handler(
    State(state): State<SharedState>,
    Query(query): Query<SyncQuery>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<LibraryDatabase>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor =
        require_authenticated_user(&state, &headers, peer_from_ext(peer), "POST /api/sync").await?;

    let is_full_sync = query
        .mode
        .as_deref()
        .map(|m| m.eq_ignore_ascii_case("full"))
        .unwrap_or(false);

    let final_db = {
        let guard = state.read().await;
        let vault = guard
            .vault(actor.id)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User vault not found"))?;
        if is_full_sync {
            let mut db = payload;
            for (game_id, entry) in &mut db.games {
                if let Some(stored) = vault.database.games.get(game_id) {
                    entry.playtime_minutes = entry.playtime_minutes.max(stored.playtime_minutes);
                    entry.base_playtime_minutes =
                        entry.base_playtime_minutes.max(stored.base_playtime_minutes);
                    entry.last_played = match (
                        entry.last_played.filter(|&t| t > 0),
                        stored.last_played.filter(|&t| t > 0),
                    ) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, b) => b,
                    };
                    if entry.trophies.is_empty() && !stored.trophies.is_empty() {
                        entry.trophies = stored.trophies.clone();
                    }
                    if entry.cover_url.is_none() && stored.cover_url.is_some() {
                        entry.cover_url = stored.cover_url.clone();
                    }
                }
            }
            db.last_updated = current_timestamp();
            db
        } else {
            let mut db = vault.database.clone();
            for (game_id, mut entry) in payload.games {
                if let Some(stored) = db.games.get(&game_id) {
                    entry.playtime_minutes = entry.playtime_minutes.max(stored.playtime_minutes);
                    entry.base_playtime_minutes =
                        entry.base_playtime_minutes.max(stored.base_playtime_minutes);
                    entry.last_played = match (
                        entry.last_played.filter(|&t| t > 0),
                        stored.last_played.filter(|&t| t > 0),
                    ) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, b) => b,
                    };
                    if entry.trophies.is_empty() && !stored.trophies.is_empty() {
                        entry.trophies = stored.trophies.clone();
                    }
                    if entry.cover_url.is_none() && stored.cover_url.is_some() {
                        entry.cover_url = stored.cover_url.clone();
                    }
                }
                db.games.insert(game_id, entry);
            }
            db.preferences = payload.preferences;
            if !payload.manual_games.is_empty() {
                db.manual_games = payload.manual_games;
            }
            db.version = payload.version;
            db.last_updated = current_timestamp();
            db
        }
    };

    {
        let guard = state.read().await;
        if let Err(e) = guard.save_user_db_atomic(actor.id, &final_db) {
            tracing::error!("Failed to atomically save user database: {}", e);
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error while saving database",
            ));
        }
    }

    let games_count = final_db.games.len();
    let synced_at = current_timestamp();

    {
        let mut write_guard = state.write().await;
        if let Some(vault) = write_guard.vault_mut(actor.id) {
            vault.database = final_db;
            vault.last_modified = std::time::SystemTime::now();
        }
        write_guard.broadcast_update(actor.id);
    }

    tracing::info!(
        "Synced {} games for user '{}' (mode: {}) at {}",
        games_count,
        actor.username,
        if is_full_sync { "full" } else { "update" },
        synced_at
    );

    Ok((
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "games_count": games_count,
            "synced_at": synced_at
        })),
    )
        .into_response())
}

/// POST /api/purge
///
/// Purges all games from the authenticated user's vault while preserving preferences/settings.
pub async fn purge_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor =
        require_authenticated_user(&state, &headers, peer_from_ext(peer), "POST /api/purge").await?;

    let mut db_to_save = {
        let guard = state.read().await;
        let vault = guard
            .vault(actor.id)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User vault not found"))?;
        vault.database.clone()
    };

    db_to_save.games.clear();
    db_to_save.last_updated = current_timestamp();

    {
        let guard = state.read().await;
        if let Err(e) = guard.save_user_db_atomic(actor.id, &db_to_save) {
            tracing::error!("Failed to save purged user database: {}", e);
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error while saving database",
            ));
        }
    }

    {
        let mut write_guard = state.write().await;
        if let Some(vault) = write_guard.vault_mut(actor.id) {
            vault.database = db_to_save;
            vault.last_modified = std::time::SystemTime::now();
        }
        write_guard.broadcast_update(actor.id);
    }

    tracing::info!("Purged games for user '{}'", actor.username);

    Ok((
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "message": "Database games purged successfully",
            "games_count": 0,
            "purged_at": current_timestamp()
        })),
    )
        .into_response())
}

async fn events_for_user_inner(
    state: SharedState,
    requested_user: Option<String>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let (rx, target_id_opt) = {
        let guard = state.read().await;
        let tid = guard.resolve_public_user_id(requested_user.as_deref());
        (guard.update_tx.subscribe(), tid)
    };
    let stream = BroadcastStream::new(rx).filter_map(move |res| match res {
        Ok(uid) if target_id_opt.is_none() || target_id_opt == Some(uid) => {
            Some(Ok(Event::default().event("update").data("refresh")))
        }
        _ => None,
    });

    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// GET /api/events
pub async fn events_handler(
    State(state): State<SharedState>,
    Query(query): Query<UserTargetQuery>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    events_for_user_inner(state, query.user).await
}

/// GET /api/u/{username}/events
pub async fn user_events_handler(
    State(state): State<SharedState>,
    Path(username): Path<String>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    events_for_user_inner(state, Some(username)).await
}

async fn passport_inner(
    state: SharedState,
    query: PassportQuery,
    path_user: Option<String>,
) -> Response {
    let target_user_raw = path_user.or_else(|| query.user.clone());
    let target_id_opt = {
        let guard = state.read().await;
        match resolve_target_user_or_not_found(&guard, target_user_raw.as_deref()) {
            Ok(opt) => opt,
            Err(err) => return err.into_response(),
        }
    };

    if let Some(target_id) = target_id_opt {
        maybe_spawn_background_syncs(&state, target_id, true, false).await;
    }

    let current_state = state.read().await;
    let empty_db = empty_library_db();
    let (db, default_username, slogan) = match target_id_opt.and_then(|id| current_state.vault(id)) {
        Some(v) => (&v.database, v.effective_username(), v.effective_slogan()),
        None => (&empty_db, "TrophyVault".to_string(), String::new()),
    };

    let achievements_data = database_to_achievements_data(db);
    let theme = PassportTheme::parse_theme(query.theme.as_deref().unwrap_or("blue"));
    let mode = query.mode.as_deref().unwrap_or("overall");
    let requested_appid = query.appid.as_deref();

    let username_override = query
        .username
        .as_deref()
        .map(|s| truncate_chars(s.trim(), 64))
        .unwrap_or(&default_username);
    let default_title = if !slogan.is_empty() {
        slogan.as_str()
    } else {
        db.preferences.title_line.as_str()
    };
    let title_override = query
        .title
        .as_deref()
        .map(|s| truncate_chars(s.trim(), 128))
        .unwrap_or(default_title);

    let mut selected_game = None;
    if mode.eq_ignore_ascii_case("single")
        || mode.eq_ignore_ascii_case("game")
        || requested_appid.is_some()
    {
        if let Some(target_id) = requested_appid {
            selected_game = achievements_data.games.iter().find(|g| {
                g.appid.as_deref() == Some(target_id) || g.name.eq_ignore_ascii_case(target_id)
            });
        }
        if selected_game.is_none()
            && (mode.eq_ignore_ascii_case("single") || mode.eq_ignore_ascii_case("game"))
        {
            selected_game = achievements_data.games.first();
        }
    }

    let svg = if let Some(game) = selected_game {
        let options = PassportOptions {
            username: username_override,
            title: title_override,
            theme,
            selected_game: Some(game),
        };
        generate_single_game_passport_svg(&achievements_data, &options)
    } else {
        let options = PassportOptions {
            username: username_override,
            title: title_override,
            theme,
            selected_game: None,
        };
        generate_overall_passport_svg(&achievements_data, &options)
    };

    make_svg_response(svg)
}

/// GET /api/passport.svg
pub async fn passport_handler(
    State(state): State<SharedState>,
    Query(query): Query<PassportQuery>,
) -> Response {
    passport_inner(state, query, None).await
}

/// GET /api/u/{username}/passport.svg
pub async fn user_passport_handler(
    State(state): State<SharedState>,
    Path(username): Path<String>,
    Query(query): Query<PassportQuery>,
) -> Response {
    passport_inner(state, query, Some(username)).await
}

async fn badge_inner(state: SharedState, query: BadgeQuery, path_user: Option<String>) -> Response {
    let target_user_raw = path_user.or_else(|| query.user.clone());
    let target_id_opt = {
        let guard = state.read().await;
        match resolve_target_user_or_not_found(&guard, target_user_raw.as_deref()) {
            Ok(opt) => opt,
            Err(err) => return err.into_response(),
        }
    };

    if let Some(target_id) = target_id_opt {
        maybe_spawn_background_syncs(&state, target_id, true, false).await;
    }

    let current_state = state.read().await;
    let empty_db = empty_library_db();
    let (db, default_uname) = match target_id_opt.and_then(|id| current_state.vault(id)) {
        Some(v) => (&v.database, v.effective_username()),
        None => (&empty_db, "TrophyVault".to_string()),
    };

    let mut achievements_data = database_to_achievements_data(db);
    achievements_data.username = query
        .username
        .as_deref()
        .map(|s| truncate_chars(s.trim(), 64).to_string())
        .unwrap_or(default_uname);

    let theme = PassportTheme::parse_theme(query.theme.as_deref().unwrap_or("blue"));
    let svg = generate_badge_svg(&achievements_data, theme);
    make_svg_response(svg)
}

/// GET /api/badge.svg
pub async fn badge_handler(
    State(state): State<SharedState>,
    Query(query): Query<BadgeQuery>,
) -> Response {
    badge_inner(state, query, None).await
}

/// GET /api/u/{username}/badge.svg
pub async fn user_badge_handler(
    State(state): State<SharedState>,
    Path(username): Path<String>,
    Query(query): Query<BadgeQuery>,
) -> Response {
    badge_inner(state, query, Some(username)).await
}

async fn stats_inner(
    state: SharedState,
    requested_user: Option<String>,
) -> Result<Json<LibraryStatsSummary>, (StatusCode, Json<serde_json::Value>)> {
    let target_id_opt = {
        let guard = state.read().await;
        resolve_target_user_or_not_found(&guard, requested_user.as_deref())?
    };

    let Some(target_id) = target_id_opt else {
        return Ok(Json(empty_stats_summary()));
    };

    maybe_spawn_background_syncs(&state, target_id, true, false).await;

    let current_state = state.read().await;
    let vault = current_state
        .vault(target_id)
        .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;
    let db = &vault.database;
    let data = database_to_achievements_data(db);
    let s = &data.stats;
    let has_avatar = resolve_avatar_path_for_vault(&current_state, vault).is_some();

    Ok(Json(LibraryStatsSummary {
        account_username: vault.user.username.clone(),
        username: vault.effective_username(),
        slogan: vault.effective_slogan(),
        title: db.preferences.title_line.clone(),
        theme: db.preferences.theme.clone(),
        total_games: db.games.len(),
        perfect_games: s.perfect_games,
        in_progress_games: s.in_progress_games,
        not_started_games: s.not_started_games,
        total_achievements: s.total_achievements,
        unlocked_achievements: s.unlocked_achievements,
        locked_achievements: s.locked_achievements,
        completion_rate: s.completion_rate,
        ovr_score: s.ovr_score,
        total_playtime_minutes: s.total_playtime_minutes,
        total_playtime_formatted: format_playtime(s.total_playtime_minutes),
        last_updated: db.last_updated,
        has_avatar,
        links: ProfileLinksSummary {
            steam_url: vault.effective_steam_profile_url(),
            recomplauncher_url: vault.effective_recomplauncher_profile_url(),
        },
    }))
}

/// GET /api/stats
pub async fn stats_handler(
    State(state): State<SharedState>,
    Query(query): Query<UserTargetQuery>,
) -> Result<Json<LibraryStatsSummary>, (StatusCode, Json<serde_json::Value>)> {
    stats_inner(state, query.user).await
}

/// GET /api/u/{username}/stats
pub async fn user_stats_handler(
    State(state): State<SharedState>,
    Path(username): Path<String>,
) -> Result<Json<LibraryStatsSummary>, (StatusCode, Json<serde_json::Value>)> {
    stats_inner(state, Some(username)).await
}

async fn games_inner(
    state: SharedState,
    requested_user: Option<String>,
) -> Result<Json<Vec<GameSummaryItem>>, (StatusCode, Json<serde_json::Value>)> {
    let target_id_opt = {
        let guard = state.read().await;
        resolve_target_user_or_not_found(&guard, requested_user.as_deref())?
    };

    let Some(target_id) = target_id_opt else {
        return Ok(Json(Vec::new()));
    };

    maybe_spawn_background_syncs(&state, target_id, true, false).await;

    let current_state = state.read().await;
    let vault = current_state
        .vault(target_id)
        .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;
    let mut games: Vec<GameSummaryItem> = vault
        .database
        .games
        .values()
        .map(|entry| GameSummaryItem {
            id: entry.id.clone(),
            name: entry.name.clone(),
            platform: entry.platform.clone(),
            appid: entry.appid.clone(),
            unlocked: entry.unlocked,
            total: entry.total,
            pct: entry.pct,
            platinum: entry.platinum,
            playtime_minutes: entry.playtime_minutes,
            playtime_formatted: format_playtime(entry.playtime_minutes as u64),
            last_played: entry.last_played.filter(|&v| v > 0),
            source: entry.source.clone(),
            last_scanned: entry.last_scanned,
            cover_url: entry.cover_url.clone(),
        })
        .collect();

    games.sort_by(|a, b| {
        b.playtime_minutes
            .cmp(&a.playtime_minutes)
            .then_with(|| b.pct.cmp(&a.pct))
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(Json(games))
}

/// GET /api/games
pub async fn games_handler(
    State(state): State<SharedState>,
    Query(query): Query<UserTargetQuery>,
) -> Result<Json<Vec<GameSummaryItem>>, (StatusCode, Json<serde_json::Value>)> {
    games_inner(state, query.user).await
}

/// GET /api/u/{username}/games
pub async fn user_games_handler(
    State(state): State<SharedState>,
    Path(username): Path<String>,
) -> Result<Json<Vec<GameSummaryItem>>, (StatusCode, Json<serde_json::Value>)> {
    games_inner(state, Some(username)).await
}

async fn game_trophies_inner(
    state: SharedState,
    requested_user: Option<String>,
    game_id: String,
) -> Result<Json<Vec<trophyvault_core::storage::SavedTrophy>>, (StatusCode, Json<serde_json::Value>)>
{
    let guard = state.read().await;
    let Some(target_id) = resolve_target_user_or_not_found(&guard, requested_user.as_deref())? else {
        return Ok(Json(Vec::new()));
    };
    let vault = guard
        .vault(target_id)
        .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;
    let db = &vault.database;

    if let Some(game) = db.games.get(&game_id) {
        return Ok(Json(game.trophies.clone()));
    }
    if let Some(game) = db
        .games
        .values()
        .find(|g| g.appid.as_deref() == Some(&game_id) || g.name.eq_ignore_ascii_case(&game_id))
    {
        return Ok(Json(game.trophies.clone()));
    }
    Ok(Json(Vec::new()))
}

/// GET /api/games/{id}/trophies
pub async fn game_trophies_handler(
    State(state): State<SharedState>,
    Path(game_id): Path<String>,
    Query(query): Query<UserTargetQuery>,
) -> Result<Json<Vec<trophyvault_core::storage::SavedTrophy>>, (StatusCode, Json<serde_json::Value>)>
{
    game_trophies_inner(state, query.user, game_id).await
}

/// GET /api/u/{username}/games/{id}/trophies
pub async fn user_game_trophies_handler(
    State(state): State<SharedState>,
    Path((username, game_id)): Path<(String, String)>,
) -> Result<Json<Vec<trophyvault_core::storage::SavedTrophy>>, (StatusCode, Json<serde_json::Value>)>
{
    game_trophies_inner(state, Some(username), game_id).await
}

async fn single_game_inner(
    state: SharedState,
    requested_user: Option<String>,
    game_id: String,
) -> Result<Json<SingleGameDetailResponse>, (StatusCode, Json<serde_json::Value>)> {
    let guard = state.read().await;
    let target_id = resolve_target_user_or_not_found(&guard, requested_user.as_deref())?
        .ok_or_else(|| json_error(StatusCode::NOT_FOUND, &format!("Game '{}' not found", game_id)))?;
    let vault = guard
        .vault(target_id)
        .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;
    let db = &vault.database;

    let target_game = db.games.get(&game_id).or_else(|| {
        db.games
            .values()
            .find(|g| g.appid.as_deref() == Some(&game_id) || g.name.eq_ignore_ascii_case(&game_id))
    });

    match target_game {
        Some(game) => Ok(Json(SingleGameDetailResponse {
            id: game.id.clone(),
            name: game.name.clone(),
            platform: game.platform.clone(),
            appid: game.appid.clone(),
            unlocked: game.unlocked,
            total: game.total,
            pct: game.pct,
            platinum: game.platinum,
            playtime_minutes: game.playtime_minutes,
            playtime_formatted: format_playtime(game.playtime_minutes as u64),
            last_played: game.last_played.filter(|&v| v > 0),
            source: game.source.clone(),
            last_scanned: game.last_scanned,
            cover_url: game.cover_url.clone(),
            trophies: game.trophies.clone(),
        })),
        None => Err(json_error(
            StatusCode::NOT_FOUND,
            &format!("Game '{}' not found", game_id),
        )),
    }
}

/// GET /api/games/{id}
pub async fn single_game_handler(
    State(state): State<SharedState>,
    Path(game_id): Path<String>,
    Query(query): Query<UserTargetQuery>,
) -> Result<Json<SingleGameDetailResponse>, (StatusCode, Json<serde_json::Value>)> {
    single_game_inner(state, query.user, game_id).await
}

/// GET /api/u/{username}/games/{id}
pub async fn user_single_game_handler(
    State(state): State<SharedState>,
    Path((username, game_id)): Path<(String, String)>,
) -> Result<Json<SingleGameDetailResponse>, (StatusCode, Json<serde_json::Value>)> {
    single_game_inner(state, Some(username), game_id).await
}

async fn get_avatar_inner(state: SharedState, requested_user: Option<String>) -> Response {
    let avatar_path_opt = {
        let guard = state.read().await;
        let Ok(Some(target_id)) = resolve_target_user_or_not_found(&guard, requested_user.as_deref()) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        guard
            .vault(target_id)
            .and_then(|v| resolve_avatar_path_for_vault(&guard, v))
    };

    let Some(path) = avatar_path_opt else {
        return StatusCode::NOT_FOUND.into_response();
    };

    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let content_type = validate_image_magic_bytes(&bytes).unwrap_or("image/png");
            let mut res = bytes.into_response();
            let headers = res.headers_mut();
            headers.insert(header::CONTENT_TYPE, content_type.parse().unwrap());
            headers.insert(header::CACHE_CONTROL, "public, max-age=60".parse().unwrap());
            res
        }
        Err(e) => {
            tracing::error!("Failed to read avatar file: {}", e);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// GET /api/avatar
pub async fn get_avatar_handler(
    State(state): State<SharedState>,
    Query(query): Query<UserTargetQuery>,
) -> Response {
    get_avatar_inner(state, query.user).await
}

/// GET /api/u/{username}/avatar
pub async fn user_get_avatar_handler(
    State(state): State<SharedState>,
    Path(username): Path<String>,
) -> Response {
    get_avatar_inner(state, Some(username)).await
}

/// POST /api/avatar
/// Uploads custom avatar image (PNG/JPEG/WebP) up to 5MB for the authenticated user.
pub async fn upload_avatar_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    body: axum::body::Bytes,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor =
        require_session_user(&state, &headers, peer_from_ext(peer), "POST /api/avatar").await?;

    if body.is_empty() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "Bad Request: Image body is empty",
        ));
    }
    if body.len() > 5 * 1024 * 1024 {
        return Err(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Payload Too Large: Avatar exceeds 5MB limit",
        ));
    }
    if validate_image_magic_bytes(&body).is_none() {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "Invalid image format: only PNG, JPEG, and WebP images are allowed",
        ));
    }

    let filename = format!("{}.png", actor.id);
    let avatar_path = {
        let guard = state.read().await;
        guard.avatar_dir.join(&filename)
    };
    if let Some(parent) = avatar_path.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }

    if let Err(e) = tokio::fs::write(&avatar_path, &body).await {
        tracing::error!("Failed to write user avatar: {}", e);
        return Err(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal server error while saving avatar",
        ));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(&avatar_path, std::fs::Permissions::from_mode(0o600)).await;
    }

    let now = current_timestamp();
    {
        let mut guard = state.write().await;
        if let Ok(conn) = guard.conn.lock() {
            let _ = update_user_avatar_filename(&conn, actor.id, Some(&filename), now);
        }
        if let Some(v) = guard.vault_mut(actor.id) {
            v.user.avatar_filename = Some(filename);
            v.user.updated_at = now;
        }
        guard.broadcast_update(actor.id);
    }

    Ok((
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "message": "Avatar uploaded successfully",
            "avatar_url": format!("/api/u/{}/avatar", actor.username)
        })),
    )
        .into_response())
}

/// DELETE /api/avatar
/// Removes the authenticated user's custom avatar.
pub async fn delete_avatar_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor =
        require_session_user(&state, &headers, peer_from_ext(peer), "DELETE /api/avatar")
            .await?;

    let (user_path_opt, remove_legacy) = {
        let guard = state.read().await;
        let p = guard.user_avatar_path(actor.id);
        let is_default = actor
            .username
            .eq_ignore_ascii_case(&guard.server_settings.default_username);
        (p, is_default && guard.legacy_avatar_path.exists())
    };

    if let Some(p) = user_path_opt {
        if let Err(e) = tokio::fs::remove_file(&p).await {
            tracing::error!("Failed to remove user avatar: {}", e);
            return Err(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error while removing avatar",
            ));
        }
    }
    if remove_legacy {
        let guard = state.read().await;
        let _ = tokio::fs::remove_file(&guard.legacy_avatar_path).await;
    }

    let now = current_timestamp();
    {
        let mut guard = state.write().await;
        if let Ok(conn) = guard.conn.lock() {
            let _ = update_user_avatar_filename(&conn, actor.id, None, now);
        }
        if let Some(v) = guard.vault_mut(actor.id) {
            v.user.avatar_filename = None;
            v.user.updated_at = now;
        }
        guard.broadcast_update(actor.id);
    }

    Ok((
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "message": "Avatar removed successfully"
        })),
    )
        .into_response())
}

fn set_optional_trimmed(slot: &mut Option<String>, input: &Option<String>) {
    if let Some(raw) = input {
        let trimmed = raw.trim();
        *slot = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
}

fn has_non_empty(value: Option<&str>) -> bool {
    value.map(|s| !s.trim().is_empty()).unwrap_or(false)
}

fn build_settings_status_for_vault(
    state: &AppState,
    vault: &UserVault,
    include_owner_details: bool,
) -> SettingsStatusResponse {
    let now = current_timestamp();
    let api_key_configured = has_non_empty(vault.settings.steam_api_key.as_deref());
    let rl_username = vault
        .settings
        .recomplauncher_username
        .clone()
        .unwrap_or_default();
    let (cr_endpoint, cr_bucket, cr_account_id) = if include_owner_details {
        (
            vault
                .settings
                .cloudredirect_s3_endpoint
                .clone()
                .unwrap_or_default(),
            vault
                .settings
                .cloudredirect_s3_bucket
                .clone()
                .unwrap_or_default(),
            vault
                .settings
                .cloudredirect_account_id
                .clone()
                .unwrap_or_default(),
        )
    } else {
        (String::new(), String::new(), String::new())
    };
    let cr_access_configured = has_non_empty(vault.settings.cloudredirect_s3_access_key.as_deref());
    let cr_secret_configured = has_non_empty(vault.settings.cloudredirect_s3_secret_key.as_deref());

    let steam_sync_msg = if include_owner_details {
        vault.last_steam_sync_message.clone()
    } else {
        sanitize_public_sync_message(
            vault.last_steam_sync_status.as_deref(),
            vault.last_steam_sync_message.as_deref(),
        )
    };
    let rl_sync_msg = if include_owner_details {
        vault.last_recomplauncher_sync_message.clone()
    } else {
        sanitize_public_sync_message(
            vault.last_recomplauncher_sync_status.as_deref(),
            vault.last_recomplauncher_sync_message.as_deref(),
        )
    };
    let cr_sync_msg = if include_owner_details {
        vault.last_cloudredirect_sync_message.clone()
    } else {
        sanitize_public_sync_message(
            vault.last_cloudredirect_sync_status.as_deref(),
            vault.last_cloudredirect_sync_message.as_deref(),
        )
    };

    SettingsStatusResponse {
        owner_username: vault.user.username.clone(),
        allow_lan_s3: state.user_allows_lan_s3(vault.user.id),
        profile: ProfileSettingsStatus {
            username: vault.effective_username(),
            slogan: vault.effective_slogan(),
            has_avatar: resolve_avatar_path_for_vault(state, vault).is_some(),
            steam_profile_url: vault.effective_steam_profile_url(),
            recomplauncher_profile_url: vault.effective_recomplauncher_profile_url(),
        },
        steam: SteamSettingsStatus {
            api_key_configured,
            steam_id: if include_owner_details {
                vault.settings.steam_id.clone()
            } else {
                String::new()
            },
            cooldown_secs: vault.settings.steam_sync_cooldown_secs,
            persona_name: vault.steam_persona_name.clone(),
            avatar_url: vault.steam_avatar_url.clone(),
            last_sync_at: vault.last_steam_sync_at,
            last_sync_status: vault.last_steam_sync_status.clone(),
            last_sync_message: steam_sync_msg,
            sync_in_progress: vault.sync_in_progress.load(Ordering::SeqCst),
            cooldown_remaining_secs: vault.cooldown_remaining_secs(now),
        },
        recomplauncher: RecompLauncherSettingsStatus {
            configured: vault.is_recomplauncher_configured(),
            username: rl_username,
            last_sync_at: vault.last_recomplauncher_sync_at,
            last_sync_status: vault.last_recomplauncher_sync_status.clone(),
            last_sync_message: rl_sync_msg,
            sync_in_progress: vault.recomplauncher_sync_in_progress.load(Ordering::SeqCst),
            cooldown_remaining_secs: vault.recomplauncher_cooldown_remaining_secs(now),
        },
        cloudredirect: CloudRedirectSettingsStatus {
            configured: vault.is_cloudredirect_configured(),
            endpoint: cr_endpoint,
            bucket: cr_bucket,
            account_id: cr_account_id,
            access_key_configured: cr_access_configured,
            secret_key_configured: cr_secret_configured,
            last_sync_at: vault.last_cloudredirect_sync_at,
            last_sync_status: vault.last_cloudredirect_sync_status.clone(),
            last_sync_message: cr_sync_msg,
            sync_in_progress: vault.cloudredirect_sync_in_progress.load(Ordering::SeqCst),
            cooldown_remaining_secs: vault.cloudredirect_cooldown_remaining_secs(now),
        },
    }
}

/// GET /api/settings
///
/// Returns sanitized settings for the authenticated user (or redacted public showcase status
/// for `?user=` when unauthenticated). Never exposes secrets.
pub async fn get_settings_handler(
    State(state): State<SharedState>,
    Query(query): Query<UserTargetQuery>,
    headers: HeaderMap,
) -> Result<Json<SettingsStatusResponse>, (StatusCode, Json<serde_json::Value>)> {
    let guard = state.read().await;
    let actor = guard.authenticate_session(&headers);

    let target_id = if let Some(ref req) = query.user.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        guard
            .find_user_id_by_username(req)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, &format!("User '{}' not found", req)))?
    } else if let Some(ref u) = actor {
        u.id
    } else {
        guard
            .resolve_public_user_id(None)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "No configured user yet"))?
    };

    let vault = guard
        .vault(target_id)
        .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;
    let include_owner_details = actor.as_ref().map(|u| u.id == target_id).unwrap_or(false);

    Ok(Json(build_settings_status_for_vault(
        &guard,
        vault,
        include_owner_details,
    )))
}

/// PUT/POST /api/settings
///
/// Updates the authenticated user's Profile, Links, Steam Web API, RecompLauncher,
/// and CloudRedirect S3 settings inside `user_metadata`.
pub async fn update_settings_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<UpdateSettingsRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor =
        require_session_user(&state, &headers, peer_from_ext(peer), "PUT /api/settings").await?;

    if let Some(ref uname) = payload.username {
        if uname.trim().chars().count() > 64 {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "Invalid display name: exceeds 64 characters",
            ));
        }
    }
    if let Some(ref slogan) = payload.slogan {
        if slogan.trim().chars().count() > 128 {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "Invalid slogan: exceeds 128 characters",
            ));
        }
    }
    if let Some(ref url) = payload.steam_profile_url {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            if let Err(msg) = validate_http_url(trimmed) {
                return Err(json_error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid Steam profile URL: {}", msg),
                ));
            }
        }
    }
    if let Some(ref url) = payload.recomplauncher_profile_url {
        let trimmed = url.trim();
        if !trimmed.is_empty() {
            if let Err(msg) = validate_http_url(trimmed) {
                return Err(json_error(
                    StatusCode::BAD_REQUEST,
                    &format!("Invalid RecompLauncher profile URL: {}", msg),
                ));
            }
        }
    }
    if let Some(ref sid) = payload.steam_id {
        let trimmed = sid.trim();
        if !trimmed.is_empty() {
            if let Err(msg) = validate_numeric_id(trimmed, "Steam ID") {
                return Err(json_error(
                    StatusCode::BAD_REQUEST,
                    &format!("{} (must be a numeric SteamID64)", msg),
                ));
            }
        }
    }
    if let Some(cooldown) = payload.steam_sync_cooldown_secs {
        if cooldown > 86_400 {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "Invalid cooldown: must be 86400 seconds (24h) or less",
            ));
        }
    }
    if let Some(ref endpoint) = payload.cloudredirect_s3_endpoint {
        let trimmed = endpoint.trim();
        if !trimmed.is_empty() {
            let allow_lan = state.read().await.user_allows_lan_s3(actor.id);
            if let Err(msg) = validate_s3_endpoint_with_policy(trimmed, allow_lan) {
                return Err(json_error(StatusCode::BAD_REQUEST, &msg));
            }
        }
    }
    if let Some(ref bucket) = payload.cloudredirect_s3_bucket {
        let trimmed = bucket.trim();
        if !trimmed.is_empty() {
            if let Err(msg) = validate_s3_bucket(trimmed) {
                return Err(json_error(StatusCode::BAD_REQUEST, &msg));
            }
        }
    }
    if let Some(ref acc) = payload.cloudredirect_account_id {
        let trimmed = acc.trim();
        if !trimmed.is_empty() {
            if let Err(msg) = validate_numeric_id(trimmed, "CloudRedirect account ID") {
                return Err(json_error(StatusCode::BAD_REQUEST, &msg));
            }
        }
    }

    let status = {
        let mut guard = state.write().await;
        let conn_arc = Arc::clone(&guard.conn);
        let new_display = payload
            .username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        {
            let vault = guard
                .vault_mut(actor.id)
                .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User vault not found"))?;

            set_optional_trimmed(&mut vault.settings.username, &payload.username);
            set_optional_trimmed(&mut vault.settings.slogan, &payload.slogan);
            set_optional_trimmed(
                &mut vault.settings.steam_profile_url,
                &payload.steam_profile_url,
            );
            set_optional_trimmed(
                &mut vault.settings.recomplauncher_profile_url,
                &payload.recomplauncher_profile_url,
            );

            if payload.clear_steam_api_key == Some(true) {
                vault.settings.steam_api_key = None;
            } else if let Some(ref key) = payload.steam_api_key {
                let trimmed = key.trim();
                if !trimmed.is_empty() {
                    vault.settings.steam_api_key = Some(trimmed.to_string());
                }
            }

            if let Some(ref sid) = payload.steam_id {
                vault.settings.steam_id = sid.trim().to_string();
            }
            if let Some(cooldown) = payload.steam_sync_cooldown_secs {
                vault.settings.steam_sync_cooldown_secs = cooldown;
            }

            set_optional_trimmed(
                &mut vault.settings.recomplauncher_username,
                &payload.recomplauncher_username,
            );
            set_optional_trimmed(
                &mut vault.settings.cloudredirect_s3_endpoint,
                &payload.cloudredirect_s3_endpoint,
            );
            set_optional_trimmed(
                &mut vault.settings.cloudredirect_s3_bucket,
                &payload.cloudredirect_s3_bucket,
            );
            set_optional_trimmed(
                &mut vault.settings.cloudredirect_account_id,
                &payload.cloudredirect_account_id,
            );

            if payload.clear_cloudredirect_s3_keys == Some(true) {
                vault.settings.cloudredirect_s3_access_key = None;
                vault.settings.cloudredirect_s3_secret_key = None;
            } else {
                if let Some(ref key) = payload.cloudredirect_s3_access_key {
                    let trimmed = key.trim();
                    if !trimmed.is_empty() {
                        vault.settings.cloudredirect_s3_access_key = Some(trimmed.to_string());
                    }
                }
                if let Some(ref secret) = payload.cloudredirect_s3_secret_key {
                    let trimmed = secret.trim();
                    if !trimmed.is_empty() {
                        vault.settings.cloudredirect_s3_secret_key = Some(trimmed.to_string());
                    }
                }
            }

            if let Some(ref dn) = new_display {
                vault.user.display_name = dn.clone();
            }

            if let Err(e) = vault.persist_settings_to_conn(&conn_arc) {
                tracing::error!("Failed persisting settings to SQLite user_metadata: {}", e);
                return Err(json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal server error while persisting settings",
                ));
            }
        }

        if let Some(ref dn) = new_display {
            if let Ok(conn) = conn_arc.lock() {
                let role = guard.vault(actor.id).map(|v| v.user.role.clone()).unwrap_or_else(|| "user".to_string());
                let disabled = guard.vault(actor.id).map(|v| v.user.disabled).unwrap_or(false);
                let _ = trophyvault_core::db::update_user_admin_fields(
                    &conn,
                    actor.id,
                    dn,
                    &role,
                    disabled,
                    current_timestamp(),
                );
            }
        }

        guard.broadcast_update(actor.id);
        let vault_ref = guard.vault(actor.id).unwrap();
        build_settings_status_for_vault(&guard, vault_ref, true)
    };

    Ok((StatusCode::OK, Json(status)).into_response())
}

async fn maybe_spawn_background_syncs(
    state: &SharedState,
    target_user_id: i64,
    include_steam: bool,
    force: bool,
) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }

    let (spawn_steam, spawn_rl, spawn_cr) = {
        let guard = state.read().await;
        let Some(vault) = guard.vault(target_user_id) else {
            return;
        };
        let now = current_timestamp();

        let s = include_steam
            && has_non_empty(vault.settings.steam_api_key.as_deref())
            && !vault.settings.steam_id.trim().is_empty()
            && !vault.sync_in_progress.load(Ordering::SeqCst)
            && (force || vault.cooldown_remaining_secs(now) == 0);

        let rl = vault.is_recomplauncher_configured()
            && !vault.recomplauncher_sync_in_progress.load(Ordering::SeqCst)
            && (force || vault.recomplauncher_cooldown_remaining_secs(now) == 0);

        let cr = vault.is_cloudredirect_configured()
            && !vault.cloudredirect_sync_in_progress.load(Ordering::SeqCst)
            && (force || vault.cloudredirect_cooldown_remaining_secs(now) == 0);

        (s, rl, cr)
    };

    if spawn_steam {
        let state_bg = state.clone();
        tokio::spawn(async move {
            let _ = run_steam_sync(state_bg, target_user_id, force).await;
        });
    }
    if spawn_rl {
        let state_bg = state.clone();
        tokio::spawn(async move {
            let _ = run_recomplauncher_sync(state_bg, target_user_id, force).await;
        });
    }
    if spawn_cr {
        let state_bg = state.clone();
        tokio::spawn(async move {
            let _ = run_cloudredirect_sync(state_bg, target_user_id, force).await;
        });
    }
}

async fn resolve_sync_target_and_auth(
    state: &SharedState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    endpoint: &str,
    requested_user: Option<&str>,
    force: bool,
) -> Result<Option<i64>, (StatusCode, Json<serde_json::Value>)> {
    if force {
        let actor = require_authenticated_user(state, headers, peer, endpoint).await?;
        let target_id = if let Some(req) = requested_user.map(str::trim).filter(|s| !s.is_empty()) {
            let guard = state.read().await;
            let resolved = guard
                .find_user_id_by_username(req)
                .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;
            if resolved != actor.id && actor.role != "admin" {
                return Err(json_error(
                    StatusCode::FORBIDDEN,
                    "Forbidden: You can only force-sync your own vault",
                ));
            }
            resolved
        } else {
            actor.id
        };
        return Ok(Some(target_id));
    }

    let guard = state.read().await;
    if let Some(req) = requested_user.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(guard.resolve_public_user_id(Some(req)));
    }
    if let Some(actor) = guard.authenticate_request(headers) {
        return Ok(Some(actor.id));
    }
    Ok(guard.resolve_public_user_id(None))
}

/// POST /api/sync/recomplauncher
pub async fn sync_recomplauncher_handler(
    State(state): State<SharedState>,
    Query(query): Query<SteamSyncQuery>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let force = query.force.unwrap_or(false);
    let wait = query.wait.unwrap_or(false);
    let Some(target_id) = resolve_sync_target_and_auth(
        &state,
        &headers,
        peer_from_ext(peer),
        "/api/sync/recomplauncher",
        query.user.as_deref(),
        force,
    )
    .await?
    else {
        return Ok((
            StatusCode::OK,
            Json(RecompLauncherSyncOutcome::NotConfigured {
                message: "No user account configured".to_string(),
            }),
        )
            .into_response());
    };

    let cooldown_secs = {
        let guard = state.read().await;
        let vault = guard
            .vault(target_id)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;

        if !vault.is_recomplauncher_configured() {
            return Ok((
                StatusCode::OK,
                Json(RecompLauncherSyncOutcome::NotConfigured {
                    message: "RecompLauncher username is not configured".to_string(),
                }),
            )
                .into_response());
        }

        if vault.recomplauncher_sync_in_progress.load(Ordering::SeqCst) {
            return Ok((StatusCode::OK, Json(RecompLauncherSyncOutcome::InProgress)).into_response());
        }

        if !force {
            let now = current_timestamp();
            let remaining = vault.recomplauncher_cooldown_remaining_secs(now);
            if remaining > 0 {
                return Ok((
                    StatusCode::OK,
                    Json(RecompLauncherSyncOutcome::Cooldown {
                        cooldown_remaining_secs: remaining,
                        cooldown_secs: vault.settings.steam_sync_cooldown_secs,
                        last_sync_at: vault.last_recomplauncher_sync_at,
                    }),
                )
                    .into_response());
            }
        }
        vault.settings.steam_sync_cooldown_secs
    };

    if wait {
        let outcome = run_recomplauncher_sync(state, target_id, force).await;
        let status_code = match &outcome {
            RecompLauncherSyncOutcome::Failed { .. } => StatusCode::BAD_GATEWAY,
            _ => StatusCode::OK,
        };
        return Ok((status_code, Json(outcome)).into_response());
    }

    let state_bg = state.clone();
    tokio::spawn(async move {
        let _ = run_recomplauncher_sync(state_bg, target_id, force).await;
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(RecompLauncherSyncOutcome::Started { cooldown_secs }),
    )
        .into_response())
}

/// POST /api/sync/cloudredirect
pub async fn sync_cloudredirect_handler(
    State(state): State<SharedState>,
    Query(query): Query<SteamSyncQuery>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let force = query.force.unwrap_or(false);
    let wait = query.wait.unwrap_or(false);
    let Some(target_id) = resolve_sync_target_and_auth(
        &state,
        &headers,
        peer_from_ext(peer),
        "/api/sync/cloudredirect",
        query.user.as_deref(),
        force,
    )
    .await?
    else {
        return Ok((
            StatusCode::OK,
            Json(CloudRedirectSyncOutcome::NotConfigured {
                message: "No user account configured".to_string(),
            }),
        )
            .into_response());
    };

    let cooldown_secs = {
        let guard = state.read().await;
        let vault = guard
            .vault(target_id)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;

        if !vault.is_cloudredirect_configured() {
            return Ok((
                StatusCode::OK,
                Json(CloudRedirectSyncOutcome::NotConfigured {
                    message: "CloudRedirect RustFS S3 endpoint, bucket, account ID, and credentials are not configured".to_string(),
                }),
            )
                .into_response());
        }

        if vault.cloudredirect_sync_in_progress.load(Ordering::SeqCst) {
            return Ok((StatusCode::OK, Json(CloudRedirectSyncOutcome::InProgress)).into_response());
        }

        if !force {
            let now = current_timestamp();
            let remaining = vault.cloudredirect_cooldown_remaining_secs(now);
            if remaining > 0 {
                return Ok((
                    StatusCode::OK,
                    Json(CloudRedirectSyncOutcome::Cooldown {
                        cooldown_remaining_secs: remaining,
                        cooldown_secs: vault.settings.steam_sync_cooldown_secs,
                        last_sync_at: vault.last_cloudredirect_sync_at,
                    }),
                )
                    .into_response());
            }
        }
        vault.settings.steam_sync_cooldown_secs
    };

    if wait {
        let outcome = run_cloudredirect_sync(state, target_id, force).await;
        let status_code = match &outcome {
            CloudRedirectSyncOutcome::Failed { .. } => StatusCode::BAD_GATEWAY,
            _ => StatusCode::OK,
        };
        return Ok((status_code, Json(outcome)).into_response());
    }

    let state_bg = state.clone();
    tokio::spawn(async move {
        let _ = run_cloudredirect_sync(state_bg, target_id, force).await;
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(CloudRedirectSyncOutcome::Started { cooldown_secs }),
    )
        .into_response())
}

/// POST /api/sync/steam
pub async fn sync_steam_handler(
    State(state): State<SharedState>,
    Query(query): Query<SteamSyncQuery>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let force = query.force.unwrap_or(false);
    let wait = query.wait.unwrap_or(false);
    let Some(target_id) = resolve_sync_target_and_auth(
        &state,
        &headers,
        peer_from_ext(peer),
        "/api/sync/steam",
        query.user.as_deref(),
        force,
    )
    .await?
    else {
        return Ok((
            StatusCode::OK,
            Json(SteamSyncOutcome::NotConfigured {
                message: "No user account configured".to_string(),
            }),
        )
            .into_response());
    };

    maybe_spawn_background_syncs(&state, target_id, false, force).await;

    let cooldown_secs = {
        let guard = state.read().await;
        let vault = guard
            .vault(target_id)
            .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;

        if !has_non_empty(vault.settings.steam_api_key.as_deref())
            || vault.settings.steam_id.trim().is_empty()
        {
            return Ok((
                StatusCode::OK,
                Json(SteamSyncOutcome::NotConfigured {
                    message: "STEAM_API_KEY or STEAM_ID is not configured".to_string(),
                }),
            )
                .into_response());
        }

        if vault.sync_in_progress.load(Ordering::SeqCst) {
            return Ok((StatusCode::OK, Json(SteamSyncOutcome::InProgress)).into_response());
        }

        if !force {
            let now = current_timestamp();
            let remaining = vault.cooldown_remaining_secs(now);
            if remaining > 0 {
                return Ok((
                    StatusCode::OK,
                    Json(SteamSyncOutcome::Cooldown {
                        cooldown_remaining_secs: remaining,
                        cooldown_secs: vault.settings.steam_sync_cooldown_secs,
                        last_sync_at: vault.last_steam_sync_at,
                    }),
                )
                    .into_response());
            }
        }
        vault.settings.steam_sync_cooldown_secs
    };

    if wait {
        let outcome = run_steam_sync(state, target_id, force).await;
        let status_code = match &outcome {
            SteamSyncOutcome::Failed { .. } => StatusCode::BAD_GATEWAY,
            _ => StatusCode::OK,
        };
        return Ok((status_code, Json(outcome)).into_response());
    }

    let state_bg = state.clone();
    tokio::spawn(async move {
        let _ = run_steam_sync(state_bg, target_id, force).await;
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(SteamSyncOutcome::Started { cooldown_secs }),
    )
        .into_response())
}
