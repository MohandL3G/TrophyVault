use axum::{
    extract::{ConnectInfo, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use trophyvault_core::db::{
    consume_invite_code, count_users, create_invite_code, create_session, create_user,
    delete_invite_code, delete_session, delete_user, delete_user_sessions, list_invite_codes,
    list_users, prune_expired_sessions, set_server_setting, update_user_admin_fields,
    update_user_api_key_hash, update_user_password, UserRecord,
};
use trophyvault_core::storage::{DatabasePreferences, LibraryDatabase};

use crate::security::{
    build_clear_session_cookie_header, build_session_cookie_header, extract_client_key,
    extract_cookie_value, generate_opaque_token, hash_password, hash_token_sha256,
    is_https_request, truncate_chars, validate_password_policy, validate_username, verify_password,
    SESSION_COOKIE_NAME, SESSION_TTL_SECS,
};
use crate::state::{current_timestamp, server_setting_keys, SharedState, UserVault};

#[derive(Debug, Serialize)]
pub struct AuthUserDto {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub has_avatar: bool,
    pub has_api_key: bool,
}

#[derive(Debug, Serialize)]
pub struct PublicUserSummaryDto {
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub has_avatar: bool,
    pub total_games: usize,
    pub perfect_games: u32,
    pub is_default: bool,
}

#[derive(Debug, Deserialize)]
pub struct SetupRequest {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    pub invite_code: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct ApiKeyActionRequest {
    pub action: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AdminSettingsUpdateRequest {
    pub registration_mode: Option<String>,
    pub default_username: Option<String>,
    pub allow_user_lan_s3: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct AdminCreateUserRequest {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    pub role: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AdminUpdateUserRequest {
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub disabled: Option<bool>,
    pub new_password: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateInviteRequest {
    pub label: Option<String>,
    pub max_uses: Option<i64>,
    pub expires_in_days: Option<u64>,
}

pub fn json_error(status: StatusCode, msg: &str) -> (StatusCode, Json<serde_json::Value>) {
    (
        status,
        Json(json!({
            "status": "error",
            "message": msg
        })),
    )
}

pub fn peer_from_ext(
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Option<SocketAddr> {
    peer.map(|axum::extract::Extension(ConnectInfo(addr))| addr)
}

pub async fn check_auth_rate_limit(
    state: &SharedState,
    client_key: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    let guard = state.read().await;
    if let Some(retry_after) = guard.auth_rate_limiter.check_blocked(client_key) {
        tracing::warn!(
            "Rate-limited auth attempt from '{}' (retry after {}s)",
            client_key,
            retry_after
        );
        return Err(json_error(
            StatusCode::TOO_MANY_REQUESTS,
            &format!(
                "Too many failed authentication attempts. Retry after {} seconds.",
                retry_after
            ),
        ));
    }
    Ok(())
}

/// Requires an authenticated web login session cookie (sync-only API keys rejected).
pub async fn require_session_user(
    state: &SharedState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    endpoint: &str,
) -> Result<UserRecord, (StatusCode, Json<serde_json::Value>)> {
    let client_key = extract_client_key(headers, peer);
    check_auth_rate_limit(state, &client_key).await?;

    let guard = state.read().await;
    if let Some(user) = guard.authenticate_session(headers) {
        guard.auth_rate_limiter.record_success(&client_key);
        return Ok(user);
    }

    guard.auth_rate_limiter.record_failure(&client_key);
    tracing::warn!(
        "Unauthorized session access attempt on {} from '{}'",
        endpoint,
        client_key
    );
    Err(json_error(
        StatusCode::UNAUTHORIZED,
        "Unauthorized: Please sign in with a valid session",
    ))
}

/// Requires an authenticated user via session cookie or personal Bearer API key.
pub async fn require_authenticated_user(
    state: &SharedState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    endpoint: &str,
) -> Result<UserRecord, (StatusCode, Json<serde_json::Value>)> {
    let client_key = extract_client_key(headers, peer);
    check_auth_rate_limit(state, &client_key).await?;

    let guard = state.read().await;
    if let Some(user) = guard.authenticate_request(headers) {
        guard.auth_rate_limiter.record_success(&client_key);
        return Ok(user);
    }

    guard.auth_rate_limiter.record_failure(&client_key);
    tracing::warn!(
        "Unauthorized access attempt on {} from '{}'",
        endpoint,
        client_key
    );
    Err(json_error(
        StatusCode::UNAUTHORIZED,
        "Unauthorized: Please sign in or provide a valid API key",
    ))
}

/// Requires an authenticated administrator via session cookie (`role == "admin"`).
pub async fn require_admin_user(
    state: &SharedState,
    headers: &HeaderMap,
    peer: Option<SocketAddr>,
    endpoint: &str,
) -> Result<UserRecord, (StatusCode, Json<serde_json::Value>)> {
    let user = require_session_user(state, headers, peer, endpoint).await?;
    if user.role != "admin" {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            "Forbidden: Administrator privileges required",
        ));
    }
    Ok(user)
}

fn user_to_dto(state: &crate::state::AppState, user: &UserRecord) -> AuthUserDto {
    AuthUserDto {
        id: user.id,
        username: user.username.clone(),
        display_name: user.display_name.clone(),
        role: user.role.clone(),
        has_avatar: state.user_avatar_path(user.id).is_some(),
        has_api_key: user.api_key_hash.is_some(),
    }
}

fn create_user_session_cookie(
    state: &crate::state::AppState,
    headers: &HeaderMap,
    user_id: i64,
) -> Result<String, (StatusCode, Json<serde_json::Value>)> {
    let token = generate_opaque_token(32)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Session token generation failed"))?;
    let token_hash = hash_token_sha256(&token);
    let now = current_timestamp();
    let expires_at = now + SESSION_TTL_SECS;

    let conn = state
        .conn
        .lock()
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
    let _ = prune_expired_sessions(&conn, now);
    create_session(&conn, &token_hash, user_id, now, expires_at)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed to persist session"))?;

    Ok(build_session_cookie_header(
        &token,
        SESSION_TTL_SECS,
        is_https_request(headers),
    ))
}

fn build_empty_user_db(display_name: &str) -> LibraryDatabase {
    LibraryDatabase {
        version: 1,
        last_updated: current_timestamp(),
        preferences: DatabasePreferences {
            username: display_name.to_string(),
            title_line: "Trophy Hunter".to_string(),
            ..Default::default()
        },
        manual_games: Vec::new(),
        games: HashMap::new(),
    }
}

/// GET /api/auth/me
///
/// Returns current session status, setup requirement state, and registration mode.
pub async fn auth_me_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Json<serde_json::Value> {
    let guard = state.read().await;
    let user = guard
        .authenticate_session(&headers)
        .map(|u| user_to_dto(&guard, &u));

    Json(json!({
        "setup_required": guard.setup_required(),
        "registration_mode": guard.server_settings.registration_mode,
        "default_username": guard.server_settings.default_username,
        "allow_user_lan_s3": guard.server_settings.allow_user_lan_s3,
        "user": user
    }))
}

/// POST /api/auth/setup
///
/// First-time admin creation endpoint on a fresh empty database.
/// Fails with 409 Conflict if any user already exists.
pub async fn auth_setup_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(payload): Json<SetupRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let username = validate_username(&payload.username)
        .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;
    validate_password_policy(&payload.password)
        .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;
    let display_name = payload
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 64).to_string())
        .unwrap_or_else(|| username.clone());

    let pw_hash = hash_password(&payload.password)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Password hashing failed"))?;

    let mut guard = state.write().await;
    let conn_arc = Arc::clone(&guard.conn);
    let now = current_timestamp();

    let created_user = {
        let conn = conn_arc
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        if count_users(&conn).unwrap_or(0) > 0 || !guard.setup_required() {
            return Err(json_error(
                StatusCode::CONFLICT,
                "Initial setup has already been completed",
            ));
        }

        let user = create_user(&conn, &username, &display_name, "admin", &pw_hash, None, now)
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed to create admin account"))?;
        let _ = set_server_setting(&conn, server_setting_keys::DEFAULT_USERNAME, &user.username);
        let _ = set_server_setting(&conn, server_setting_keys::REGISTRATION_MODE, "closed");
        let _ = set_server_setting(&conn, server_setting_keys::ALLOW_USER_LAN_S3, "false");
        user
    };

    let empty_db = build_empty_user_db(&display_name);
    if let Err(e) = guard.save_user_db_atomic(created_user.id, &empty_db) {
        tracing::error!("Failed initializing admin library: {}", e);
    }

    let vault = UserVault::new_empty(created_user.clone(), &guard.config, empty_db);
    let _ = vault.persist_settings_to_conn(&conn_arc);
    guard.server_settings.default_username = created_user.username.clone();
    guard.server_settings.registration_mode = "closed".to_string();
    guard.server_settings.allow_user_lan_s3 = false;
    guard.insert_vault(vault);

    let cookie = create_user_session_cookie(&guard, &headers, created_user.id)?;
    let user_dto = user_to_dto(&guard, &created_user);
    tracing::info!("Completed first-time Admin setup for '{}'", created_user.username);

    let mut res = (
        StatusCode::CREATED,
        Json(json!({
            "status": "ok",
            "user": user_dto
        })),
    )
        .into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie.parse().unwrap());
    Ok(res)
}

/// POST /api/auth/login
///
/// Authenticates a user with username + password and sets an HTTP-only session cookie.
pub async fn auth_login_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<LoginRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let client_key = extract_client_key(&headers, peer_from_ext(peer));
    check_auth_rate_limit(&state, &client_key).await?;

    let guard = state.read().await;
    let candidate = guard
        .find_user_id_by_username(&payload.username)
        .and_then(|id| guard.vault(id))
        .map(|v| v.user.clone());

    let valid = match candidate {
        Some(ref u) if !u.disabled => verify_password(&payload.password, &u.password_hash),
        _ => {
            // Perform equivalent work when user is absent or disabled to avoid timing discrepancy
            let _ = verify_password(
                &payload.password,
                "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            );
            false
        }
    };

    if !valid {
        guard.auth_rate_limiter.record_failure(&client_key);
        tracing::warn!(
            "Failed login attempt for username '{}' from '{}'",
            payload.username.trim(),
            client_key
        );
        return Err(json_error(
            StatusCode::UNAUTHORIZED,
            "Invalid username or password",
        ));
    }

    let user = candidate.unwrap();
    guard.auth_rate_limiter.record_success(&client_key);
    let cookie = create_user_session_cookie(&guard, &headers, user.id)?;
    let user_dto = user_to_dto(&guard, &user);

    let mut res = (
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "user": user_dto
        })),
    )
        .into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie.parse().unwrap());
    Ok(res)
}

/// POST /api/auth/logout
///
/// Invalidates the active session token in SQLite and clears the session cookie.
pub async fn auth_logout_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Response {
    if let Some(raw_token) = extract_cookie_value(&headers, SESSION_COOKIE_NAME) {
        let token_hash = hash_token_sha256(&raw_token);
        let guard = state.read().await;
        if let Ok(conn) = guard.conn.lock() {
            let _ = delete_session(&conn, &token_hash);
        };
    }

    let clear_cookie = build_clear_session_cookie_header(is_https_request(&headers));
    let mut res = (StatusCode::OK, Json(json!({ "status": "ok" }))).into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, clear_cookie.parse().unwrap());
    res
}

/// POST /api/auth/register
///
/// Registers a standard user account according to `server_settings.registration_mode`
/// (`open`, `invite`, or `closed`).
pub async fn auth_register_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<RegisterRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let client_key = extract_client_key(&headers, peer_from_ext(peer));
    check_auth_rate_limit(&state, &client_key).await?;

    let username = validate_username(&payload.username)
        .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;
    validate_password_policy(&payload.password)
        .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;
    let display_name = payload
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 64).to_string())
        .unwrap_or_else(|| username.clone());

    let pw_hash = hash_password(&payload.password)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Password hashing failed"))?;

    let mut guard = state.write().await;
    if guard.setup_required() {
        return Err(json_error(
            StatusCode::CONFLICT,
            "Server requires first-time Admin setup via /api/auth/setup first",
        ));
    }

    let mode = guard.server_settings.registration_mode.clone();
    if mode == "closed" {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            "Registration is closed by the server administrator",
        ));
    }

    if guard.find_user_id_by_username(&username).is_some() {
        return Err(json_error(StatusCode::CONFLICT, "Username is already taken"));
    }

    let conn_arc = Arc::clone(&guard.conn);
    let now = current_timestamp();

    let created_user = {
        let mut conn = conn_arc
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;

        if mode == "invite" {
            let raw_code = payload.invite_code.as_deref().map(str::trim).unwrap_or("");
            if raw_code.is_empty() {
                return Err(json_error(
                    StatusCode::FORBIDDEN,
                    "An invite code is required to register on this server",
                ));
            }
            let code_hash = hash_token_sha256(raw_code);
            let ok = consume_invite_code(&mut conn, &code_hash, now)
                .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Invite verification failed"))?;
            if !ok {
                guard.auth_rate_limiter.record_failure(&client_key);
                return Err(json_error(
                    StatusCode::FORBIDDEN,
                    "Invalid or expired invite code",
                ));
            }
        }

        create_user(&conn, &username, &display_name, "user", &pw_hash, None, now)
            .map_err(|_| json_error(StatusCode::CONFLICT, "Username is already taken"))?
    };

    let empty_db = build_empty_user_db(&display_name);
    let _ = guard.save_user_db_atomic(created_user.id, &empty_db);
    let vault = UserVault::new_empty(created_user.clone(), &guard.config, empty_db);
    let _ = vault.persist_settings_to_conn(&conn_arc);
    guard.insert_vault(vault);
    guard.auth_rate_limiter.record_success(&client_key);

    let cookie = create_user_session_cookie(&guard, &headers, created_user.id)?;
    let user_dto = user_to_dto(&guard, &created_user);
    tracing::info!("Registered new user account '{}'", created_user.username);

    let mut res = (
        StatusCode::CREATED,
        Json(json!({
            "status": "ok",
            "user": user_dto
        })),
    )
        .into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie.parse().unwrap());
    Ok(res)
}

/// POST /api/auth/password
///
/// Updates the authenticated user's password after verifying their current password.
pub async fn auth_change_password_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<ChangePasswordRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor = require_session_user(&state, &headers, peer_from_ext(peer), "POST /api/auth/password").await?;
    if !verify_password(&payload.current_password, &actor.password_hash) {
        return Err(json_error(
            StatusCode::UNAUTHORIZED,
            "Current password is incorrect",
        ));
    }
    validate_password_policy(&payload.new_password)
        .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;

    let new_hash = hash_password(&payload.new_password)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Password hashing failed"))?;
    let now = current_timestamp();

    let mut guard = state.write().await;
    {
        let conn = guard
            .conn
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        update_user_password(&conn, actor.id, &new_hash, now)
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed updating password"))?;
        let _ = delete_user_sessions(&conn, actor.id);
    }
    if let Some(v) = guard.vault_mut(actor.id) {
        v.user.password_hash = new_hash;
        v.user.updated_at = now;
    }

    let cookie = create_user_session_cookie(&guard, &headers, actor.id)?;
    let mut res = (
        StatusCode::OK,
        Json(json!({ "status": "ok", "message": "Password updated successfully" })),
    )
        .into_response();
    res.headers_mut()
        .insert(header::SET_COOKIE, cookie.parse().unwrap());
    Ok(res)
}

/// POST /api/auth/api-key
///
/// Generates/rotates (`action = "rotate"`) or revokes (`action = "revoke"`) the signed-in user's personal API key.
pub async fn auth_api_key_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<ApiKeyActionRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor = require_session_user(&state, &headers, peer_from_ext(peer), "POST /api/auth/api-key").await?;
    let revoke = payload
        .action
        .as_deref()
        .map(|s| s.eq_ignore_ascii_case("revoke"))
        .unwrap_or(false);
    let now = current_timestamp();

    let (raw_key_opt, hash_opt) = if revoke {
        (None, None)
    } else {
        let raw_hex = generate_opaque_token(24)
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "API key generation failed"))?;
        let token = format!("tv_{}", raw_hex);
        let h = hash_token_sha256(&token);
        (Some(token), Some(h))
    };

    let mut guard = state.write().await;
    {
        let conn = guard
            .conn
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        update_user_api_key_hash(&conn, actor.id, hash_opt.as_deref(), now)
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed updating API key"))?;
    }
    if let Some(v) = guard.vault_mut(actor.id) {
        v.user.api_key_hash = hash_opt;
        v.user.updated_at = now;
    }

    Ok((
        StatusCode::OK,
        Json(json!({
            "status": "ok",
            "api_key": raw_key_opt,
            "has_api_key": raw_key_opt.is_some()
        })),
    )
        .into_response())
}

/// GET /api/users
///
/// Public directory of non-disabled hunter profiles (safe public fields only).
pub async fn list_public_users_handler(State(state): State<SharedState>) -> Json<Vec<PublicUserSummaryDto>> {
    let guard = state.read().await;
    let default_lower = guard.server_settings.default_username.to_ascii_lowercase();
    let mut users: Vec<PublicUserSummaryDto> = guard
        .vaults
        .values()
        .filter(|v| !v.user.disabled)
        .map(|v| {
            let perfect_games = v.database.games.values().filter(|g| g.platinum).count() as u32;
            PublicUserSummaryDto {
                username: v.user.username.clone(),
                display_name: v.effective_username(),
                role: v.user.role.clone(),
                has_avatar: guard.user_avatar_path(v.user.id).is_some(),
                total_games: v.database.games.len(),
                perfect_games,
                is_default: v.user.username.to_ascii_lowercase() == default_lower,
            }
        })
        .collect();
    users.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.username.to_ascii_lowercase().cmp(&b.username.to_ascii_lowercase()))
    });
    Json(users)
}

/// GET /api/admin/settings (Admin only)
pub async fn admin_get_settings_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    require_admin_user(&state, &headers, peer_from_ext(peer), "GET /api/admin/settings").await?;
    let guard = state.read().await;
    Ok(Json(json!({
        "registration_mode": guard.server_settings.registration_mode,
        "default_username": guard.server_settings.default_username,
        "allow_user_lan_s3": guard.server_settings.allow_user_lan_s3,
        "users_count": guard.vaults.len()
    })))
}

/// PUT /api/admin/settings (Admin only)
pub async fn admin_update_settings_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<AdminSettingsUpdateRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    require_admin_user(&state, &headers, peer_from_ext(peer), "PUT /api/admin/settings").await?;
    let mut guard = state.write().await;

    if let Some(ref mode_raw) = payload.registration_mode {
        let mode = mode_raw.trim().to_ascii_lowercase();
        if mode != "open" && mode != "invite" && mode != "closed" {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "registration_mode must be 'open', 'invite', or 'closed'",
            ));
        }
        guard.server_settings.registration_mode = mode;
    }

    if let Some(ref def_user) = payload.default_username {
        let trimmed = def_user.trim();
        let target_id = guard
            .find_user_id_by_username(trimmed)
            .ok_or_else(|| json_error(StatusCode::BAD_REQUEST, "Default showcase user does not exist"))?;
        let canonical = guard.vaults[&target_id].user.username.clone();
        if guard.vaults[&target_id].user.disabled {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "Cannot set a disabled user as the default showcase",
            ));
        }
        guard.server_settings.default_username = canonical;
    }

    if let Some(allow_lan) = payload.allow_user_lan_s3 {
        guard.server_settings.allow_user_lan_s3 = allow_lan;
    }

    {
        let conn = guard
            .conn
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        let _ = set_server_setting(
            &conn,
            server_setting_keys::REGISTRATION_MODE,
            &guard.server_settings.registration_mode,
        );
        let _ = set_server_setting(
            &conn,
            server_setting_keys::DEFAULT_USERNAME,
            &guard.server_settings.default_username,
        );
        let _ = set_server_setting(
            &conn,
            server_setting_keys::ALLOW_USER_LAN_S3,
            if guard.server_settings.allow_user_lan_s3 {
                "true"
            } else {
                "false"
            },
        );
    }

    Ok(Json(json!({
        "status": "ok",
        "registration_mode": guard.server_settings.registration_mode,
        "default_username": guard.server_settings.default_username,
        "allow_user_lan_s3": guard.server_settings.allow_user_lan_s3
    })))
}

/// GET /api/admin/users (Admin only)
pub async fn admin_list_users_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<Vec<serde_json::Value>>, (StatusCode, Json<serde_json::Value>)> {
    require_admin_user(&state, &headers, peer_from_ext(peer), "GET /api/admin/users").await?;
    let guard = state.read().await;
    let users = {
        let conn = guard
            .conn
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        list_users(&conn).unwrap_or_default()
    };

    let out = users
        .into_iter()
        .map(|u| {
            let total_games = guard
                .vault(u.id)
                .map(|v| v.database.games.len())
                .unwrap_or(0);
            json!({
                "id": u.id,
                "username": u.username,
                "display_name": u.display_name,
                "role": u.role,
                "disabled": u.disabled,
                "has_avatar": guard.user_avatar_path(u.id).is_some(),
                "total_games": total_games,
                "created_at": u.created_at
            })
        })
        .collect();
    Ok(Json(out))
}

/// POST /api/admin/users (Admin only)
pub async fn admin_create_user_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<AdminCreateUserRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    require_admin_user(&state, &headers, peer_from_ext(peer), "POST /api/admin/users").await?;
    let username = validate_username(&payload.username)
        .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;
    validate_password_policy(&payload.password)
        .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;
    let role = payload
        .role
        .as_deref()
        .map(|r| r.trim().to_ascii_lowercase())
        .unwrap_or_else(|| "user".to_string());
    if role != "admin" && role != "user" {
        return Err(json_error(StatusCode::BAD_REQUEST, "role must be 'admin' or 'user'"));
    }
    let display_name = payload
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 64).to_string())
        .unwrap_or_else(|| username.clone());
    let pw_hash = hash_password(&payload.password)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Password hashing failed"))?;

    let mut guard = state.write().await;
    if guard.find_user_id_by_username(&username).is_some() {
        return Err(json_error(StatusCode::CONFLICT, "Username already exists"));
    }

    let conn_arc = Arc::clone(&guard.conn);
    let now = current_timestamp();
    let user = {
        let conn = conn_arc
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        create_user(&conn, &username, &display_name, &role, &pw_hash, None, now)
            .map_err(|_| json_error(StatusCode::CONFLICT, "Username already exists"))?
    };

    let empty_db = build_empty_user_db(&display_name);
    let _ = guard.save_user_db_atomic(user.id, &empty_db);
    let vault = UserVault::new_empty(user.clone(), &guard.config, empty_db);
    let _ = vault.persist_settings_to_conn(&conn_arc);
    guard.insert_vault(vault);

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "status": "ok",
            "user": user_to_dto(&guard, &user)
        })),
    )
        .into_response())
}

/// PATCH /api/admin/users/{id} (Admin only)
pub async fn admin_update_user_handler(
    State(state): State<SharedState>,
    Path(target_id): Path<i64>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<AdminUpdateUserRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let actor = require_admin_user(&state, &headers, peer_from_ext(peer), "PATCH /api/admin/users").await?;
    let mut guard = state.write().await;
    let current = guard
        .vault(target_id)
        .map(|v| v.user.clone())
        .ok_or_else(|| json_error(StatusCode::NOT_FOUND, "User not found"))?;

    let display_name = payload
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 64).to_string())
        .unwrap_or_else(|| current.display_name.clone());
    let role = payload
        .role
        .as_deref()
        .map(|r| r.trim().to_ascii_lowercase())
        .unwrap_or_else(|| current.role.clone());
    if role != "admin" && role != "user" {
        return Err(json_error(StatusCode::BAD_REQUEST, "role must be 'admin' or 'user'"));
    }
    let disabled = payload.disabled.unwrap_or(current.disabled);

    if actor.id == target_id && (disabled || role != "admin") {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "Cannot disable or demote your own administrator account",
        ));
    }

    let new_pw_hash = if let Some(ref pw) = payload.new_password {
        if !pw.is_empty() {
            validate_password_policy(pw)
                .map_err(|e| json_error(StatusCode::BAD_REQUEST, &e))?;
            Some(
                hash_password(pw)
                    .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Password hash failed"))?,
            )
        } else {
            None
        }
    } else {
        None
    };

    let now = current_timestamp();
    {
        let conn = guard
            .conn
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        update_user_admin_fields(&conn, target_id, &display_name, &role, disabled, now)
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed updating user"))?;
        if let Some(ref h) = new_pw_hash {
            update_user_password(&conn, target_id, h, now)
                .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed updating password"))?;
            let _ = delete_user_sessions(&conn, target_id);
        }
        if disabled {
            let _ = delete_user_sessions(&conn, target_id);
        }
    }

    if let Some(v) = guard.vault_mut(target_id) {
        v.user.display_name = display_name;
        v.user.role = role;
        v.user.disabled = disabled;
        v.user.updated_at = now;
        if let Some(h) = new_pw_hash {
            v.user.password_hash = h;
        }
    }

    Ok(Json(json!({ "status": "ok" })))
}

/// DELETE /api/admin/users/{id} (Admin only)
pub async fn admin_delete_user_handler(
    State(state): State<SharedState>,
    Path(target_id): Path<i64>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let actor = require_admin_user(&state, &headers, peer_from_ext(peer), "DELETE /api/admin/users").await?;
    if actor.id == target_id {
        return Err(json_error(
            StatusCode::BAD_REQUEST,
            "Cannot delete your own administrator account",
        ));
    }

    let mut guard = state.write().await;
    if guard.vault(target_id).is_none() {
        return Err(json_error(StatusCode::NOT_FOUND, "User not found"));
    }

    {
        let conn = guard
            .conn
            .lock()
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
        delete_user(&conn, target_id)
            .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed deleting user"))?;
    }
    guard.remove_vault(target_id);
    if guard
        .vaults
        .values()
        .all(|v| v.user.username.to_ascii_lowercase() != guard.server_settings.default_username.to_ascii_lowercase())
    {
        guard.server_settings.default_username = actor.username;
    }

    Ok(Json(json!({ "status": "ok" })))
}

/// GET /api/admin/invites (Admin only)
pub async fn admin_list_invites_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    require_admin_user(&state, &headers, peer_from_ext(peer), "GET /api/admin/invites").await?;
    let guard = state.read().await;
    let conn = guard
        .conn
        .lock()
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
    let list = list_invite_codes(&conn).unwrap_or_default();
    Ok(Json(json!(list)))
}

/// POST /api/admin/invites (Admin only)
pub async fn admin_create_invite_handler(
    State(state): State<SharedState>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
    Json(payload): Json<CreateInviteRequest>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let actor = require_admin_user(&state, &headers, peer_from_ext(peer), "POST /api/admin/invites").await?;
    let raw_hex = generate_opaque_token(12)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Invite generation failed"))?;
    let raw_code = format!("tv-inv-{}", raw_hex);
    let code_hash = hash_token_sha256(&raw_code);
    let code_prefix = raw_code.chars().take(12).collect::<String>();
    let label = truncate_chars(payload.label.as_deref().unwrap_or("").trim(), 64).to_string();
    let max_uses = payload.max_uses.unwrap_or(1).clamp(1, 1000);
    let now = current_timestamp();
    let expires_at = payload
        .expires_in_days
        .filter(|&d| d > 0 && d <= 365)
        .map(|d| now + d * 86_400);

    let guard = state.read().await;
    let conn = guard
        .conn
        .lock()
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
    let rec = create_invite_code(
        &conn,
        &code_hash,
        &code_prefix,
        &label,
        Some(actor.id),
        now,
        expires_at,
        max_uses,
    )
    .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed creating invite"))?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "status": "ok",
            "invite_code": raw_code,
            "record": rec
        })),
    )
        .into_response())
}

/// DELETE /api/admin/invites/{id} (Admin only)
pub async fn admin_delete_invite_handler(
    State(state): State<SharedState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    peer: Option<axum::extract::Extension<ConnectInfo<SocketAddr>>>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    require_admin_user(&state, &headers, peer_from_ext(peer), "DELETE /api/admin/invites").await?;
    let guard = state.read().await;
    let conn = guard
        .conn
        .lock()
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database lock error"))?;
    delete_invite_code(&conn, id)
        .map_err(|_| json_error(StatusCode::INTERNAL_SERVER_ERROR, "Failed deleting invite"))?;
    Ok(Json(json!({ "status": "ok" })))
}
