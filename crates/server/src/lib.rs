pub mod auth;
pub mod badge;
pub mod cloudredirect;
pub mod db;
pub mod handlers;
pub mod recomplauncher;
pub mod security;
pub mod state;
pub mod steam;

use axum::{
    extract::{DefaultBodyLimit, Request},
    handler::HandlerWithoutStateExt,
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::IntoResponse,
    routing::{delete, get, patch, post},
    Router,
};
use std::path::PathBuf;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::state::SharedState;

const AVATAR_MAX_BODY_BYTES: usize = 5 * 1024 * 1024 + 1024;
const CSP_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' https: data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

/// Adds hardened HTTP security headers to every response.
async fn security_headers_middleware(req: Request, next: Next) -> impl IntoResponse {
    let path = req.uri().path().to_string();
    let is_app_shell_or_asset = path == "/"
        || path.starts_with("/u/")
        || path.ends_with(".html")
        || path.ends_with(".js")
        || path.ends_with(".css");
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.entry(header::X_CONTENT_TYPE_OPTIONS).or_insert(HeaderValue::from_static("nosniff"));
    headers.entry(header::X_FRAME_OPTIONS).or_insert(HeaderValue::from_static("DENY"));
    headers.entry(header::REFERRER_POLICY).or_insert(HeaderValue::from_static("strict-origin-when-cross-origin"));
    headers.entry(header::HeaderName::from_static("permissions-policy")).or_insert(HeaderValue::from_static("camera=(), microphone=(), geolocation=()"));
    headers.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static(CSP_POLICY));
    if is_app_shell_or_asset {
        headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-cache"));
    }
    res
}

/// Fallback HTML response when static assets are not yet populated.
async fn default_fallback() -> impl IntoResponse {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>TrophyVault Web Server</title>
  <style>
    body { font-family: system-ui, sans-serif; background: #040c16; color: #f0f6fc; margin: 0; padding: 3rem; }
    h1 { color: #00f0ff; letter-spacing: 2px; }
    p { color: #8da4be; font-size: 1.1rem; }
    a { color: #ffd700; text-decoration: none; }
    a:hover { text-decoration: underline; }
    ul { list-style: none; padding: 0; }
    li { margin: 0.5rem 0; font-family: monospace; font-size: 1.05rem; }
    .badge { display: inline-block; padding: 2px 8px; border-radius: 4px; background: #0c3b5e; color: #00f0ff; font-weight: bold; }
  </style>
</head>
<body>
  <h1>TROPHYVAULT // SERVER <span class="badge">ONLINE</span></h1>
  <p>Self-hosted TrophyVault Sync Backend &amp; GitHub Camo Vector Showcase</p>
  <hr style="border: none; border-top: 1px solid #134267; margin: 2rem 0;">
  <h3>Active Endpoints:</h3>
  <ul>
    <li>&bull; <a href="/api/stats">/api/stats</a> &mdash; Library Summary JSON</li>
    <li>&bull; <a href="/api/games">/api/games</a> &mdash; Games &amp; Trophies JSON</li>
    <li>&bull; <a href="/api/passport.svg">/api/passport.svg</a> &mdash; Vector HUD Achievements Passport</li>
    <li>&bull; <a href="/api/badge.svg">/api/badge.svg</a> &mdash; Compact 400x100 GitHub Profile HUD Badge</li>
    <li>&bull; <span style="color:#ff3366;">POST</span> /api/sync &mdash; Desktop Remote Sync (Bearer Auth)</li>
    <li>&bull; <span style="color:#ff3366;">POST</span> /api/purge &mdash; Purge Database (Bearer / Admin Auth)</li>
    <li>&bull; <a href="/api/events">/api/events</a> &mdash; Server-Sent Events (SSE) Live Feed</li>
  </ul>
</body>
</html>"#,
    )
}

/// Creates the complete Axum router for the TrophyVault web server.
pub fn create_app(state: SharedState, static_dir: PathBuf) -> Router {
    let public_cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::HEAD, Method::OPTIONS]);

    let public_read_router = Router::new()
        .route("/api/health", get(handlers::health_handler))
        .route("/api/users", get(auth::list_public_users_handler))
        .route("/api/passport.svg", get(handlers::passport_handler))
        .route("/api/u/{username}/passport.svg", get(handlers::user_passport_handler))
        .route("/api/badge.svg", get(handlers::badge_handler))
        .route("/api/u/{username}/badge.svg", get(handlers::user_badge_handler))
        .route("/api/stats", get(handlers::stats_handler))
        .route("/api/u/{username}/stats", get(handlers::user_stats_handler))
        .route("/api/games", get(handlers::games_handler))
        .route("/api/u/{username}/games", get(handlers::user_games_handler))
        .route("/api/games/{id}", get(handlers::single_game_handler))
        .route("/api/u/{username}/games/{id}", get(handlers::user_single_game_handler))
        .route("/api/games/{id}/trophies", get(handlers::game_trophies_handler))
        .route("/api/u/{username}/games/{id}/trophies", get(handlers::user_game_trophies_handler))
        .layer(public_cors.clone());

    let avatar_router = Router::new()
        .route(
            "/api/avatar",
            get(handlers::get_avatar_handler)
                .layer(public_cors.clone())
                .post(handlers::upload_avatar_handler)
                .delete(handlers::delete_avatar_handler),
        )
        .route(
            "/api/u/{username}/avatar",
            get(handlers::user_get_avatar_handler).layer(public_cors),
        )
        .layer(DefaultBodyLimit::max(AVATAR_MAX_BODY_BYTES));

    let api_router = Router::new()
        .merge(public_read_router)
        .merge(avatar_router)
        .route("/api/auth/me", get(auth::auth_me_handler))
        .route("/api/auth/setup", post(auth::auth_setup_handler))
        .route("/api/auth/login", post(auth::auth_login_handler))
        .route("/api/auth/logout", post(auth::auth_logout_handler))
        .route("/api/auth/register", post(auth::auth_register_handler))
        .route("/api/auth/password", post(auth::auth_change_password_handler))
        .route("/api/auth/api-key", post(auth::auth_api_key_handler))
        .route(
            "/api/admin/settings",
            get(auth::admin_get_settings_handler).put(auth::admin_update_settings_handler),
        )
        .route(
            "/api/admin/users",
            get(auth::admin_list_users_handler).post(auth::admin_create_user_handler),
        )
        .route(
            "/api/admin/users/{id}",
            patch(auth::admin_update_user_handler).delete(auth::admin_delete_user_handler),
        )
        .route(
            "/api/admin/invites",
            get(auth::admin_list_invites_handler).post(auth::admin_create_invite_handler),
        )
        .route("/api/admin/invites/{id}", delete(auth::admin_delete_invite_handler))
        .route("/api/sync", post(handlers::sync_handler))
        .route("/api/sync/steam", post(handlers::sync_steam_handler))
        .route("/api/sync/recomplauncher", post(handlers::sync_recomplauncher_handler))
        .route("/api/sync/cloudredirect", post(handlers::sync_cloudredirect_handler))
        .route(
            "/api/settings",
            get(handlers::get_settings_handler)
                .put(handlers::update_settings_handler)
                .post(handlers::update_settings_handler),
        )
        .route("/api/purge", post(handlers::purge_handler))
        .route("/api/events", get(handlers::events_handler))
        .route("/api/u/{username}/events", get(handlers::user_events_handler));

    let index_file = static_dir.join("index.html");
    let router_with_static = if static_dir.exists() && index_file.exists() {
        let spa_dir = ServeDir::new(&static_dir).fallback(ServeFile::new(&index_file));
        api_router.fallback_service(spa_dir)
    } else if static_dir.exists() {
        api_router.fallback_service(ServeDir::new(&static_dir).fallback(default_fallback.into_service()))
    } else {
        api_router.fallback_service(ServeDir::new("static").fallback(default_fallback.into_service()))
    };

    router_with_static
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
