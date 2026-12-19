use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use http_body_util::BodyExt;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;
use trophyvault_core::storage::{
    DatabasePreferences, LibraryDatabase, SavedGameEntry, SavedTrophy,
};
use trophyvault_server::{
    create_app,
    state::{AppState, ServerConfig},
};

fn create_test_db() -> LibraryDatabase {
    let mut games = HashMap::new();
    games.insert(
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
            trophies: vec![SavedTrophy {
                id: "0".to_string(),
                name: "The Dark Soul".to_string(),
                description: "All achievements unlocked".to_string(),
                grade: String::new(),
                unlocked: true,
                unlocked_time: Some(1730000000),
            }],
        },
    );
    games.insert(
        "palworld".to_string(),
        SavedGameEntry {
            id: "palworld".to_string(),
            name: "Palworld".to_string(),
            platform: "Steam".to_string(),
            appid: Some("1623730".to_string()),
            unlocked: 15,
            total: 30,
            pct: 50,
            platinum: false,
            base_playtime_minutes: 0,
            playtime_minutes: 2400,
            last_played: Some(1730100000),
            source: "steam".to_string(),
            last_scanned: 1730100000,
            cover_url: None,
            trophies: Vec::new(),
        },
    );

    LibraryDatabase {
        version: 1,
        last_updated: 1730200000,
        preferences: DatabasePreferences {
            username: "HunterOfYharnam".to_string(),
            title_line: "Trophy Collector".to_string(),
            theme: "CyberpunkCyan".to_string(),
            steam_path: None,
            steam_id: Some("76561198000000000".to_string()),
            export_path: None,
            auto_sync: true,
            sync_settings: None,
        },
        manual_games: Vec::new(),
        games,
    }
}

fn setup_test_app() -> (axum::Router, tempfile::TempDir, String) {
    let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let db_path = temp_dir.path().join("test_db.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let api_key = "test-secret-token".to_string();
    let config = ServerConfig {
        port: 5050,
        api_key: api_key.clone(),
        admin_password: Some("admin-pass-123".to_string()),
        username: None,
        slogan: None,
        db_path,
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        ..ServerConfig::default()
    };

    let test_db = create_test_db();
    let state = Arc::new(RwLock::new(AppState::with_database(&config, test_db)));
    let app = create_app(state, static_dir);

    (app, temp_dir, api_key)
}

async fn extract_session_cookie_from_auth(res: axum::response::Response) -> String {
    let set_cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .expect("Expected Set-Cookie header")
        .to_str()
        .unwrap()
        .to_string();
    set_cookie.split(';').next().unwrap().to_string()
}

async fn setup_fresh_admin(app: &axum::Router, username: &str, password: &str) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/setup")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "username": username, "password": password }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    extract_session_cookie_from_auth(res).await
}

async fn login_user_cookie(app: &axum::Router, username: &str, password: &str) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/login")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "username": username, "password": password }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    extract_session_cookie_from_auth(res).await
}

#[tokio::test]
async fn test_health_endpoint() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/health")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(body["status"], "ok");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["version"], "0.4.0");
}

#[tokio::test]
async fn test_stats_endpoint() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/stats")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let stats: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();

    assert_eq!(stats["username"], "HunterOfYharnam");
    assert_eq!(stats["slogan"], "");
    assert_eq!(stats["has_avatar"], false);
    assert_eq!(stats["total_games"], 2);
    assert_eq!(stats["perfect_games"], 1);
    assert_eq!(stats["total_achievements"], 73);
    assert_eq!(stats["unlocked_achievements"], 58);
}

#[tokio::test]
async fn test_profile_settings_persistence_and_rendering() {
    let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let db_path = temp_dir.path().join("profile_db.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: String::new(),
        admin_password: Some("admin-pass-123".to_string()),
        db_path: db_path.clone(),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        ..ServerConfig::default()
    };

    let state = Arc::new(RwLock::new(AppState::new(&config)));
    let app = create_app(state, static_dir.clone());
    let admin_cookie = setup_fresh_admin(&app, "MohandL3G", "admin-pass-123").await;

    // 1. Update username and slogan via PUT /api/settings
    let update_body = serde_json::json!({
        "username": "CyberHunter",
        "slogan": "SLAYER OF NIGHTMARES"
    });
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(update_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let settings_json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(settings_json["profile"]["username"], "CyberHunter");
    assert_eq!(settings_json["profile"]["slogan"], "SLAYER OF NIGHTMARES");
    assert_eq!(settings_json["profile"]["has_avatar"], false);

    // 2. Verify /api/stats returns persisted profile username and slogan
    let stats_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/stats").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(stats_res.status(), StatusCode::OK);
    let stats_bytes = stats_res.into_body().collect().await.unwrap().to_bytes();
    let stats: serde_json::Value = serde_json::from_slice(&stats_bytes).unwrap();
    assert_eq!(stats["username"], "CyberHunter");
    assert_eq!(stats["slogan"], "SLAYER OF NIGHTMARES");

    // 3. Verify /api/passport.svg and /api/badge.svg render persisted profile fields & default Blue theme
    let passport_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/passport.svg")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(passport_res.status(), StatusCode::OK);
    let passport_svg = String::from_utf8(
        passport_res.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
    .unwrap();
    assert!(passport_svg.contains("CyberHunter"));
    assert!(passport_svg.contains("SLAYER OF NIGHTMARES"));
    assert!(passport_svg.contains("#00f0ff"));

    let badge_res = app
        .oneshot(
            Request::builder()
                .uri("/api/badge.svg")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(badge_res.status(), StatusCode::OK);
    let badge_svg = String::from_utf8(
        badge_res.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
    .unwrap();
    assert!(badge_svg.contains("CyberHunter"));
    assert!(badge_svg.contains("#00f0ff"));

    // 4. Reload AppState from disk and verify profile persists in SQLite metadata
    let reloaded = AppState::new(&config);
    let admin_vault = reloaded.vault(1).expect("admin vault 1");
    assert_eq!(admin_vault.effective_username(), "CyberHunter");
    assert_eq!(admin_vault.effective_slogan(), "SLAYER OF NIGHTMARES");
}

#[tokio::test]
async fn test_empty_api_key_never_matches_empty_bearer_token() {
    let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: String::new(),
        admin_password: Some("admin-pass-123".to_string()),
        db_path: temp_dir.path().join("empty_key.db"),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        ..ServerConfig::default()
    };

    let state = Arc::new(RwLock::new(AppState::new(&config)));
    let app = create_app(state, static_dir);

    let sync_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer ")
                .body(Body::from(serde_json::to_string(&create_test_db()).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_res.status(), StatusCode::UNAUTHORIZED);

    let purge_res = app
        .oneshot(
            Request::builder()
                .uri("/api/purge")
                .method("POST")
                .header(header::AUTHORIZATION, "Bearer ")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(purge_res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_passport_and_badge_red_and_normal_color_themes() {
    let (app, _temp, _key) = setup_test_app();

    let cases = [
        ("blue", "#00f0ff"),
        ("gold", "#ffd700"),
        ("red", "#ff3366"),
        ("green", "#00ff88"),
        ("purple", "#bb86fc"),
    ];

    for (theme, expected_hex) in cases {
        let passport_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/passport.svg?theme={}", theme))
                    .method("GET")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(passport_res.status(), StatusCode::OK);
        let passport_svg = String::from_utf8(
            passport_res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(
            passport_svg.contains(expected_hex),
            "passport theme '{}' did not contain {}",
            theme,
            expected_hex
        );

        let badge_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/badge.svg?theme={}", theme))
                    .method("GET")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(badge_res.status(), StatusCode::OK);
        let badge_svg = String::from_utf8(
            badge_res.into_body().collect().await.unwrap().to_bytes().to_vec(),
        )
        .unwrap();
        assert!(
            badge_svg.contains(expected_hex),
            "badge theme '{}' did not contain {}",
            theme,
            expected_hex
        );
    }
}

#[tokio::test]
async fn test_avatar_endpoints_crud_and_auth() {
    let (app, temp_dir, _key) = setup_test_app();
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;

    // 1. GET /api/avatar when not uploaded -> 404
    let req = Request::builder().uri("/api/avatar").method("GET").body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 2. POST /api/avatar unauthorized (no cookie) -> 401
    let fake_png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];
    let req = Request::builder()
        .uri("/api/avatar")
        .method("POST")
        .body(Body::from(fake_png.clone()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 3. POST /api/avatar authorized with session cookie -> 200
    let req = Request::builder()
        .uri("/api/avatar")
        .method("POST")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::from(fake_png.clone()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Verify per-user avatar file was written
    assert!(temp_dir.path().join("avatars").join("1.png").exists());

    // 4. GET /api/avatar -> 200 with image/png
    let req = Request::builder().uri("/api/avatar").method("GET").body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get(header::CONTENT_TYPE).unwrap(), "image/png");
    let downloaded = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(downloaded.to_vec(), fake_png);

    // 5. DELETE /api/avatar unauthorized -> 401
    let req = Request::builder().uri("/api/avatar").method("DELETE").body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 6. DELETE /api/avatar authorized with session cookie -> 200
    let req = Request::builder()
        .uri("/api/avatar")
        .method("DELETE")
        .header(header::COOKIE, admin_cookie)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // File should be deleted
    assert!(!temp_dir.path().join("avatars").join("1.png").exists());

    // 7. GET /api/avatar again -> 404
    let req = Request::builder().uri("/api/avatar").method("GET").body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_games_endpoint() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/games")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let games: Vec<serde_json::Value> = serde_json::from_slice(&body_bytes).unwrap();

    assert_eq!(games.len(), 2);
    // Highest playtime first (DARK SOULS III with 5400m)
    assert_eq!(games[0]["name"], "DARK SOULS III");
    assert_eq!(games[0]["pct"], 100);
    assert_eq!(games[0]["platinum"], true);
}

#[tokio::test]
async fn test_passport_svg_endpoint() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/passport.svg?theme=gold&mode=overall")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Verify Camo headers
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/svg+xml; charset=utf-8"
    );
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-cache, no-store, must-revalidate, max-age=0, s-maxage=0"
    );
    assert_eq!(res.headers().get(header::PRAGMA).unwrap(), "no-cache");
    assert_eq!(res.headers().get(header::EXPIRES).unwrap(), "0");
    assert!(res.headers().get(header::ETAG).unwrap().to_str().unwrap().starts_with("W/\""));

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let svg_str = String::from_utf8(body_bytes.to_vec()).unwrap();
    assert!(svg_str.contains("<svg"));
    assert!(svg_str.contains("</svg>"));
    assert!(svg_str.contains("HunterOfYharnam"));
}

#[tokio::test]
async fn test_badge_svg_endpoint() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/badge.svg?theme=cyberpunk")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Verify Camo headers
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/svg+xml; charset=utf-8"
    );
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-cache, no-store, must-revalidate, max-age=0, s-maxage=0"
    );
    assert!(res.headers().contains_key(header::ETAG));

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let svg_str = String::from_utf8(body_bytes.to_vec()).unwrap();
    assert!(svg_str.contains("viewBox=\"0 0 400 100\""));
    assert!(svg_str.contains("TROPHYVAULT // HUD"));
    assert!(svg_str.contains("GAMES"));
    assert!(svg_str.contains("PERFECT"));
}

#[tokio::test]
async fn test_sync_unauthorized() {
    let (app, _temp, _key) = setup_test_app();

    // Missing header
    let req = Request::builder()
        .uri("/api/sync")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_string(&create_test_db()).unwrap()))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Invalid token
    let req2 = Request::builder()
        .uri("/api/sync")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, "Bearer wrong-token")
        .body(Body::from(serde_json::to_string(&create_test_db()).unwrap()))
        .unwrap();

    let res2 = app.oneshot(req2).await.unwrap();
    assert_eq!(res2.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_sync_success_and_state_update() {
    let (app, temp, api_key) = setup_test_app();

    let mut new_db = create_test_db();
    new_db.preferences.username = "UpdatedHunter".to_string();
    new_db.games.insert(
        "eldenring".to_string(),
        SavedGameEntry {
            id: "eldenring".to_string(),
            name: "Elden Ring".to_string(),
            platform: "Steam".to_string(),
            appid: Some("1245620".to_string()),
            unlocked: 42,
            total: 42,
            pct: 100,
            platinum: true,
            base_playtime_minutes: 0,
            playtime_minutes: 12000,
            last_played: Some(1730300000),
            source: "steam".to_string(),
            last_scanned: 1730300000,
            cover_url: None,
            trophies: Vec::new(),
        },
    );

    let req = Request::builder()
        .uri("/api/sync")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {}", api_key))
        .body(Body::from(serde_json::to_string(&new_db).unwrap()))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let resp: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(resp["status"], "ok");
    assert_eq!(resp["games_count"], 3);

    // Verify disk persistence in user-scoped SQLite tables
    let db_path = temp.path().join("test_db.db");
    assert!(db_path.exists());
    let conn = trophyvault_core::db::open_or_create_db(&db_path).unwrap();
    let disk_db =
        trophyvault_core::db::load_user_library_database(&conn, 1, "MohandL3G").unwrap();
    assert_eq!(disk_db.preferences.username, "UpdatedHunter");
    assert!(disk_db.games.contains_key("eldenring"));

    // Verify GET /api/stats now shows 3 games and UpdatedHunter
    let stats_req = Request::builder()
        .uri("/api/stats")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let stats_res = app.oneshot(stats_req).await.unwrap();
    assert_eq!(stats_res.status(), StatusCode::OK);
    let stats_bytes = stats_res.into_body().collect().await.unwrap().to_bytes();
    let stats: serde_json::Value = serde_json::from_slice(&stats_bytes).unwrap();
    assert_eq!(stats["username"], "HunterOfYharnam");
    assert_eq!(stats["total_games"], 3);
    assert_eq!(stats["perfect_games"], 2);
}

#[tokio::test]
async fn test_static_index_serving() {
    let static_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("static");
    let temp_dir = tempfile::tempdir().unwrap();
    let config = ServerConfig {
        port: 5050,
        api_key: "key".to_string(),
        admin_password: Some("admin-pass-123".to_string()),
        username: None,
        slogan: None,
        db_path: temp_dir.path().join("db.db"),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        ..ServerConfig::default()
    };
    let state = Arc::new(RwLock::new(AppState::new(&config)));
    let app = create_app(state, static_dir);

    let req = Request::builder().uri("/").method("GET").body(Body::empty()).unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(html.contains("TrophyVault") || html.contains("<!DOCTYPE html>"));
}

#[tokio::test]
async fn test_default_fallback_html() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let ct = res.headers().get(header::CONTENT_TYPE).unwrap().to_str().unwrap();
    assert!(ct.contains("text/html"));
    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body_str = String::from_utf8(body_bytes.to_vec()).unwrap();
    assert!(body_str.contains("TROPHYVAULT // SERVER"));
}

#[tokio::test]
async fn test_incremental_update_sync_preserves_unmentioned_games() {
    let (app, _temp, api_key) = setup_test_app();

    // Initial server db has "374320" (A) and "palworld" (B)
    let games_req = Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap();
    let games_res = app.clone().oneshot(games_req).await.unwrap();
    assert_eq!(games_res.status(), StatusCode::OK);
    let bytes = games_res.into_body().collect().await.unwrap().to_bytes();
    let initial_games: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(initial_games.len(), 2);

    // Client sends payload containing only A (updated) and C (added); B is omitted!
    let mut payload = LibraryDatabase {
        version: 1,
        last_updated: 1730500000,
        preferences: DatabasePreferences::default(),
        manual_games: Vec::new(),
        games: HashMap::new(),
    };

    // A: 374320 updated
    payload.games.insert(
        "374320".to_string(),
        SavedGameEntry {
            id: "374320".to_string(),
            name: "DARK SOULS III: Deluxe".to_string(),
            platform: "Steam".to_string(),
            appid: Some("374320".to_string()),
            unlocked: 43,
            total: 43,
            pct: 100,
            platinum: true,
            base_playtime_minutes: 0,
            playtime_minutes: 9999,
            last_played: Some(1730500000),
            source: "steam".to_string(),
            last_scanned: 1730500000,
            cover_url: None,
            trophies: Vec::new(),
        },
    );

    // C: eldenring added
    payload.games.insert(
        "eldenring".to_string(),
        SavedGameEntry {
            id: "eldenring".to_string(),
            name: "Elden Ring".to_string(),
            platform: "Steam".to_string(),
            appid: Some("1245620".to_string()),
            unlocked: 42,
            total: 42,
            pct: 100,
            platinum: true,
            base_playtime_minutes: 0,
            playtime_minutes: 15000,
            last_played: Some(1730500000),
            source: "steam".to_string(),
            last_scanned: 1730500000,
            cover_url: None,
            trophies: Vec::new(),
        },
    );

    // Test default sync mode (mode=update)
    let sync_req = Request::builder()
        .uri("/api/sync?mode=update")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {}", api_key))
        .body(Body::from(serde_json::to_string(&payload).unwrap()))
        .unwrap();

    let sync_res = app.clone().oneshot(sync_req).await.unwrap();
    assert_eq!(sync_res.status(), StatusCode::OK);

    // Verify GET /api/games: MUST contain A, B, and C! (B is preserved)
    let check_req = Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap();
    let check_res = app.oneshot(check_req).await.unwrap();
    assert_eq!(check_res.status(), StatusCode::OK);
    let check_bytes = check_res.into_body().collect().await.unwrap().to_bytes();
    let final_games: Vec<serde_json::Value> = serde_json::from_slice(&check_bytes).unwrap();

    assert_eq!(final_games.len(), 3);
    let ids: Vec<&str> = final_games.iter().map(|g| g["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"374320"));
    assert!(ids.contains(&"palworld")); // B preserved!
    assert!(ids.contains(&"eldenring")); // C added!

    // Verify A was updated
    let ds3 = final_games.iter().find(|g| g["id"] == "374320").unwrap();
    assert_eq!(ds3["name"], "DARK SOULS III: Deluxe");
    assert_eq!(ds3["playtime_minutes"], 9999);
}

#[tokio::test]
async fn test_full_sync_overwrites_entire_games_database() {
    let (app, _temp, api_key) = setup_test_app();

    // Initial server db has "374320" (A) and "palworld" (B)
    // Client sends full sync payload with ONLY game C ("eldenring")
    let mut payload = LibraryDatabase {
        version: 1,
        last_updated: 1730500000,
        preferences: DatabasePreferences::default(),
        manual_games: Vec::new(),
        games: HashMap::new(),
    };

    payload.games.insert(
        "eldenring".to_string(),
        SavedGameEntry {
            id: "eldenring".to_string(),
            name: "Elden Ring".to_string(),
            platform: "Steam".to_string(),
            appid: Some("1245620".to_string()),
            unlocked: 42,
            total: 42,
            pct: 100,
            platinum: true,
            base_playtime_minutes: 0,
            playtime_minutes: 15000,
            last_played: Some(1730500000),
            source: "steam".to_string(),
            last_scanned: 1730500000,
            cover_url: None,
            trophies: Vec::new(),
        },
    );

    let sync_req = Request::builder()
        .uri("/api/sync?mode=full")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {}", api_key))
        .body(Body::from(serde_json::to_string(&payload).unwrap()))
        .unwrap();

    let sync_res = app.clone().oneshot(sync_req).await.unwrap();
    assert_eq!(sync_res.status(), StatusCode::OK);

    // Verify GET /api/games: MUST ONLY contain C ("eldenring")
    let check_req = Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap();
    let check_res = app.oneshot(check_req).await.unwrap();
    assert_eq!(check_res.status(), StatusCode::OK);
    let check_bytes = check_res.into_body().collect().await.unwrap().to_bytes();
    let final_games: Vec<serde_json::Value> = serde_json::from_slice(&check_bytes).unwrap();

    assert_eq!(final_games.len(), 1);
    assert_eq!(final_games[0]["id"], "eldenring");
    assert_eq!(final_games[0]["name"], "Elden Ring");
}

#[tokio::test]
async fn test_purge_endpoint_auth_and_clearing() {
    let (app, temp, api_key) = setup_test_app();

    // 1. Unauthorized purge (no auth header) -> 401
    let req1 = Request::builder()
        .uri("/api/purge")
        .method("POST")
        .body(Body::empty())
        .unwrap();
    let res1 = app.clone().oneshot(req1).await.unwrap();
    assert_eq!(res1.status(), StatusCode::UNAUTHORIZED);

    // 2. Unauthorized purge (invalid token) -> 401
    let req2 = Request::builder()
        .uri("/api/purge")
        .method("POST")
        .header(header::AUTHORIZATION, "Bearer invalid-token")
        .body(Body::empty())
        .unwrap();
    let res2 = app.clone().oneshot(req2).await.unwrap();
    assert_eq!(res2.status(), StatusCode::UNAUTHORIZED);

    // 3. Authorized purge via Bearer token -> 200
    let req3 = Request::builder()
        .uri("/api/purge")
        .method("POST")
        .header(header::AUTHORIZATION, format!("Bearer {}", api_key))
        .body(Body::empty())
        .unwrap();
    let res3 = app.clone().oneshot(req3).await.unwrap();
    assert_eq!(res3.status(), StatusCode::OK);
    let body_bytes = res3.into_body().collect().await.unwrap().to_bytes();
    let body_json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(body_json["status"], "ok");
    assert_eq!(body_json["games_count"], 0);

    // 4. Verify GET /api/games is now empty
    let games_req = Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap();
    let games_res = app.clone().oneshot(games_req).await.unwrap();
    assert_eq!(games_res.status(), StatusCode::OK);
    let bytes = games_res.into_body().collect().await.unwrap().to_bytes();
    let games: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(games.len(), 0);

    // 5. Verify GET /api/stats reflects empty games
    let stats_req = Request::builder().uri("/api/stats").method("GET").body(Body::empty()).unwrap();
    let stats_res = app.oneshot(stats_req).await.unwrap();
    assert_eq!(stats_res.status(), StatusCode::OK);
    let bytes = stats_res.into_body().collect().await.unwrap().to_bytes();
    let stats: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(stats["total_games"], 0);
    assert_eq!(stats["perfect_games"], 0);

    // 6. Verify disk persistence in SQLite
    let db_path = temp.path().join("test_db.db");
    assert!(db_path.exists());
    let conn = trophyvault_core::db::open_or_create_db(&db_path).unwrap();
    let disk_db = trophyvault_core::db::load_user_library_database(&conn, 1, "MohandL3G").unwrap();
    assert!(disk_db.games.is_empty());
}

#[tokio::test]
async fn test_events_endpoint_sse() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/events")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/event-stream"
    );
}

#[tokio::test]
async fn test_avatar_upload_and_delete_with_admin_session() {
    let (app, temp_dir, _key) = setup_test_app();
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;
    let fake_png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];

    // 1. Upload PNG bytes with admin session cookie succeeds
    let req = Request::builder()
        .uri("/api/avatar")
        .method("POST")
        .header(header::COOKIE, admin_cookie.clone())
        .body(Body::from(fake_png.clone()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(temp_dir.path().join("avatars").join("1.png").exists());

    // 2. GET /api/avatar returns 200
    let req = Request::builder().uri("/api/avatar").method("GET").body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get(header::CONTENT_TYPE).unwrap(), "image/png");
    let downloaded = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(downloaded.to_vec(), fake_png);

    // 3. DELETE /api/avatar succeeds
    let req = Request::builder()
        .uri("/api/avatar")
        .method("DELETE")
        .header(header::COOKIE, admin_cookie)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(!temp_dir.path().join("avatars").join("1.png").exists());
}

#[tokio::test]
async fn test_avatar_upload_fails_with_api_key_only() {
    let (app, temp_dir, api_key) = setup_test_app();
    let fake_png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x01];

    // Attempting avatar upload with Bearer <api_key> returns 401 UNAUTHORIZED (session required)
    let req = Request::builder()
        .uri("/api/avatar")
        .method("POST")
        .header(header::AUTHORIZATION, format!("Bearer {}", api_key))
        .body(Body::from(fake_png))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert!(!temp_dir.path().join("avatars").join("1.png").exists());

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(body["status"], "error");
    assert_eq!(body["message"], "Unauthorized: Please sign in with a valid session");
}

#[tokio::test]
async fn test_server_migrates_existing_json_to_sqlite_on_startup() {
    let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let json_path = temp_dir.path().join("library_database.json");
    let db_path = temp_dir.path().join("trophyvault.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    // 1. Create a legacy JSON database file
    let sample_db = create_test_db();
    let json_str = serde_json::to_string_pretty(&sample_db).unwrap();
    std::fs::write(&json_path, json_str).unwrap();

    // 2. Initialize AppState using AppState::new (which executes auto-migration)
    let config = ServerConfig {
        port: 5050,
        api_key: "test-token".to_string(),
        admin_password: Some("admin-pass-123".to_string()),
        username: None,
        slogan: None,
        db_path: db_path.clone(),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        ..ServerConfig::default()
    };

    let state = Arc::new(RwLock::new(AppState::new(&config)));
    let app = create_app(state, static_dir);

    // 3. Verify SQLite database was created
    assert!(db_path.exists());

    // 4. Verify /api/games returns migrated games querying through SQLite
    let req = Request::builder()
        .uri("/api/games")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let body_bytes = res.into_body().collect().await.unwrap().to_bytes();
    let games: Vec<serde_json::Value> = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(games.len(), 2);
    assert_eq!(games[0]["id"], "374320");
    assert_eq!(games[0]["playtime_minutes"], 5400);

    // 5. Verify /api/stats reflects the migrated games and preferences
    let stats_req = Request::builder()
        .uri("/api/stats")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let stats_res = app.oneshot(stats_req).await.unwrap();
    assert_eq!(stats_res.status(), StatusCode::OK);

    let stats_bytes = stats_res.into_body().collect().await.unwrap().to_bytes();
    let stats: serde_json::Value = serde_json::from_slice(&stats_bytes).unwrap();
    assert_eq!(stats["username"], "MohandL3G");
    assert_eq!(stats["total_games"], 2);
    assert_eq!(stats["perfect_games"], 1);

    // 6. Direct query on SQLite user_trophies table to verify persistence
    let conn = trophyvault_core::db::open_or_create_db(&db_path).unwrap();
    let trophy_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM user_trophies WHERE user_id = 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(trophy_count, 1);
}

#[tokio::test]
async fn test_server_config_path_resolution_and_migration() {
    use trophyvault_server::state::resolve_sqlite_path;
    use std::path::Path;

    assert_eq!(
        resolve_sqlite_path(Path::new("/data/library_database.json")),
        Path::new("/data/library_database.db")
    );
    assert_eq!(
        resolve_sqlite_path(Path::new("/data/trophyvault.db")),
        Path::new("/data/trophyvault.db")
    );
    assert_eq!(
        resolve_sqlite_path(Path::new("./data/trophyvault.db")),
        Path::new("./data/trophyvault.db")
    );
}

#[tokio::test]
async fn test_server_playtime_protection_update_mode() {
    let (app, _temp, api_key) = setup_test_app();

    // In initial setup, DARK SOULS III has 5400 minutes.
    // Client attempts to sync payload with lower playtime (e.g. 120 minutes)
    let mut payload = create_test_db();
    if let Some(ds3) = payload.games.get_mut("374320") {
        ds3.playtime_minutes = 120;
    }

    let req = Request::builder()
        .uri("/api/sync?mode=update")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {}", api_key))
        .body(Body::from(serde_json::to_string(&payload).unwrap()))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Verify playtime_minutes remained at max(5400, 120) = 5400
    let games_req = Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap();
    let games_res = app.oneshot(games_req).await.unwrap();
    let bytes = games_res.into_body().collect().await.unwrap().to_bytes();
    let games: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    let ds3 = games.iter().find(|g| g["id"] == "374320").unwrap();
    assert_eq!(ds3["playtime_minutes"], 5400);
}

#[tokio::test]
async fn test_server_playtime_protection_full_mode() {
    let (app, _temp, api_key) = setup_test_app();

    // In initial setup, DARK SOULS III has 5400 minutes.
    // Client attempts a full sync with lower playtime (e.g. 0 minutes)
    let mut payload = create_test_db();
    if let Some(ds3) = payload.games.get_mut("374320") {
        ds3.playtime_minutes = 0;
    }

    let req = Request::builder()
        .uri("/api/sync?mode=full")
        .method("POST")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {}", api_key))
        .body(Body::from(serde_json::to_string(&payload).unwrap()))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Verify playtime_minutes remained at max(5400, 0) = 5400
    let games_req = Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap();
    let games_res = app.oneshot(games_req).await.unwrap();
    let bytes = games_res.into_body().collect().await.unwrap().to_bytes();
    let games: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    let ds3 = games.iter().find(|g| g["id"] == "374320").unwrap();
    assert_eq!(ds3["playtime_minutes"], 5400);
}

#[tokio::test]
async fn test_game_trophies_endpoint() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/games/374320/trophies")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let trophies: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    assert!(!trophies.is_empty());
    assert_eq!(trophies[0]["id"], "0");
    assert_eq!(trophies[0]["name"], "The Dark Soul");
    assert_eq!(trophies[0]["grade"], "");
    assert_eq!(trophies[0]["unlocked"], true);
}

#[tokio::test]
async fn test_single_game_detail_endpoint() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/games/374320")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let game: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(game["id"], "374320");
    assert_eq!(game["name"], "DARK SOULS III");
    assert_eq!(game["trophies"][0]["name"], "The Dark Soul");
}

#[tokio::test]
async fn test_settings_get_never_exposes_secrets_and_defaults() {
    let (app, _temp, _key) = setup_test_app();

    let req = Request::builder()
        .uri("/api/settings")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();

    assert_eq!(json["profile"]["username"], "HunterOfYharnam");
    assert_eq!(json["profile"]["slogan"], "");
    assert_eq!(json["profile"]["has_avatar"], false);
    assert_eq!(json["profile"]["steam_profile_url"], "");
    assert_eq!(json["profile"]["recomplauncher_profile_url"], "");
    assert_eq!(json["steam"]["api_key_configured"], false);
    assert_eq!(json["steam"]["steam_id"], "");
    assert_eq!(json["steam"]["cooldown_secs"], 300);
    assert_eq!(json["steam"]["sync_in_progress"], false);
    assert_eq!(json["recomplauncher"]["configured"], false);
    assert_eq!(json["recomplauncher"]["username"], "");
    assert_eq!(json["recomplauncher"]["sync_in_progress"], false);
    assert_eq!(json["cloudredirect"]["configured"], false);
    assert_eq!(json["cloudredirect"]["endpoint"], "");
    assert_eq!(json["cloudredirect"]["bucket"], "");
    assert_eq!(json["cloudredirect"]["account_id"], "");
    assert_eq!(json["cloudredirect"]["access_key_configured"], false);
    assert_eq!(json["cloudredirect"]["secret_key_configured"], false);
    assert_eq!(json["cloudredirect"]["sync_in_progress"], false);
    assert!(json["steam"].get("api_key").is_none());
    assert!(json["steam"].get("api_key_from_env").is_none());
    assert!(json["steam"].get("api_key_source").is_none());
    assert!(json["cloudredirect"].get("access_key").is_none());
    assert!(json["cloudredirect"].get("secret_key").is_none());
}

#[tokio::test]
async fn test_settings_update_requires_admin_and_persists_to_sqlite() {
    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("settings_test.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: "sync-only-token".to_string(),
        admin_password: Some("super-admin-pass".to_string()),
        db_path: db_path.clone(),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        ..ServerConfig::default()
    };

    let state = Arc::new(RwLock::new(AppState::new(&config)));
    let app = create_app(state, static_dir.clone());

    let admin_cookie = setup_fresh_admin(&app, "MohandL3G", "super-admin-pass").await;

    let update_body = serde_json::json!({
        "username": "VaultAdmin",
        "slogan": "TROPHY COLLECTOR",
        "steam_profile_url": "https://steamcommunity.com/id/vaultadmin",
        "recomplauncher_profile_url": "https://recomplauncher.com/achievements/u/VaultAdmin",
        "steam_api_key": "secret-steam-key-12345",
        "steam_id": "76561198000012345",
        "steam_sync_cooldown_secs": 120,
        "recomplauncher_username": "VaultAdmin",
        "cloudredirect_s3_endpoint": "http://192.168.0.100:9000",
        "cloudredirect_s3_bucket": "cloudredirect",
        "cloudredirect_account_id": "462943940",
        "cloudredirect_s3_access_key": "cr-access-123",
        "cloudredirect_s3_secret_key": "cr-secret-999"
    });

    // 1. Unauthenticated -> 401
    let res1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(update_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res1.status(), StatusCode::UNAUTHORIZED);

    // 2. API_KEY alone -> 401 (session strictly required)
    let res2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, "Bearer sync-only-token")
                .body(Body::from(update_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res2.status(), StatusCode::UNAUTHORIZED);

    // 3. Valid admin session cookie -> 200 OK
    let res3 = app
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie)
                .body(Body::from(update_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res3.status(), StatusCode::OK);

    let bytes = res3.into_body().collect().await.unwrap().to_bytes();
    let body_str = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(!body_str.contains("secret-steam-key-12345"));
    assert!(!body_str.contains("cr-access-123"));
    assert!(!body_str.contains("cr-secret-999"));

    let json: serde_json::Value = serde_json::from_str(&body_str).unwrap();
    assert_eq!(json["profile"]["username"], "VaultAdmin");
    assert_eq!(json["profile"]["slogan"], "TROPHY COLLECTOR");
    assert_eq!(
        json["profile"]["steam_profile_url"],
        "https://steamcommunity.com/id/vaultadmin"
    );
    assert_eq!(
        json["profile"]["recomplauncher_profile_url"],
        "https://recomplauncher.com/achievements/u/VaultAdmin"
    );
    assert_eq!(json["steam"]["api_key_configured"], true);
    assert_eq!(json["steam"]["steam_id"], "76561198000012345");
    assert_eq!(json["steam"]["cooldown_secs"], 120);
    assert_eq!(json["recomplauncher"]["configured"], true);
    assert_eq!(json["recomplauncher"]["username"], "VaultAdmin");
    assert_eq!(json["recomplauncher"]["sync_in_progress"], false);
    assert_eq!(json["cloudredirect"]["configured"], true);
    assert_eq!(json["cloudredirect"]["endpoint"], "http://192.168.0.100:9000");
    assert_eq!(json["cloudredirect"]["bucket"], "cloudredirect");
    assert_eq!(json["cloudredirect"]["account_id"], "462943940");
    assert_eq!(json["cloudredirect"]["access_key_configured"], true);
    assert_eq!(json["cloudredirect"]["secret_key_configured"], true);
    assert_eq!(json["cloudredirect"]["sync_in_progress"], false);

    // 4. Reload AppState from disk and verify SQLite metadata persistence survives restart
    let reloaded_state = AppState::new(&config);
    let reloaded_vault = reloaded_state.vault(1).expect("admin vault 1 missing after reload");
    assert_eq!(reloaded_vault.settings.username.as_deref(), Some("VaultAdmin"));
    assert_eq!(reloaded_vault.settings.slogan.as_deref(), Some("TROPHY COLLECTOR"));
    assert_eq!(
        reloaded_vault.settings.steam_api_key.as_deref(),
        Some("secret-steam-key-12345")
    );
    assert_eq!(reloaded_vault.settings.steam_id, "76561198000012345");
    assert_eq!(reloaded_vault.settings.steam_sync_cooldown_secs, 120);
    assert_eq!(
        reloaded_vault.settings.recomplauncher_username.as_deref(),
        Some("VaultAdmin")
    );
    assert_eq!(
        reloaded_vault.settings.cloudredirect_s3_endpoint.as_deref(),
        Some("http://192.168.0.100:9000")
    );
    assert_eq!(
        reloaded_vault.settings.cloudredirect_s3_bucket.as_deref(),
        Some("cloudredirect")
    );
    assert_eq!(
        reloaded_vault.settings.cloudredirect_account_id.as_deref(),
        Some("462943940")
    );
    assert_eq!(
        reloaded_vault.settings.cloudredirect_s3_access_key.as_deref(),
        Some("cr-access-123")
    );
    assert_eq!(
        reloaded_vault.settings.cloudredirect_s3_secret_key.as_deref(),
        Some("cr-secret-999")
    );

    // 5. Verify DB-only strictness: AppState::new ignores config values and loads strictly from SQLite metadata
    let mut ignored_config = config.clone();
    ignored_config.steam_api_key = Some("ignored-env-key".to_string());
    ignored_config.steam_id = "99999999999999999".to_string();
    ignored_config.username = Some("IgnoredUser".to_string());
    let db_only_state = AppState::new(&ignored_config);
    let db_only_vault = db_only_state.vault(1).expect("admin vault 1 missing on db_only reload");
    assert_eq!(
        db_only_vault.settings.steam_api_key.as_deref(),
        Some("secret-steam-key-12345")
    );
    assert_eq!(db_only_vault.settings.steam_id, "76561198000012345");
    assert_eq!(db_only_vault.effective_username(), "VaultAdmin");
}

#[tokio::test]
async fn test_steam_sync_mock_server_ingestion_monotonic_and_cooldown() {
    use axum::extract::Query as AxumQuery;
    use axum::routing::get;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let owned_calls = Arc::new(AtomicUsize::new(0));
    let owned_calls_clone = Arc::clone(&owned_calls);

    let mock_router = axum::Router::new()
        .route(
            "/ISteamUser/GetPlayerSummaries/v0002/",
            get(|| async {
                axum::Json(serde_json::json!({
                    "response": {
                        "players": [{
                            "steamid": "76561198423209668",
                            "personaname": "MohandL3G",
                            "profileurl": "https://steamcommunity.com/id/MohandL3G/",
                            "avatarfull": "https://avatars.steamstatic.com/test_full.jpg"
                        }]
                    }
                }))
            }),
        )
        .route(
            "/IPlayerService/GetOwnedGames/v0001/",
            get(move || {
                let counter = Arc::clone(&owned_calls_clone);
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    axum::Json(serde_json::json!({
                        "response": {
                            "game_count": 3,
                            "games": [
                                {
                                    "appid": 1086940,
                                    "name": "Baldur's Gate 3",
                                    "playtime_forever": 14500,
                                    "rtime_last_played": 1732700000,
                                    "has_community_visible_stats": true
                                },
                                {
                                    "appid": 1623730,
                                    "name": "Palworld",
                                    "playtime_forever": 100,
                                    "rtime_last_played": 1732600000,
                                    "has_community_visible_stats": true
                                },
                                {
                                    "appid": 999999,
                                    "name": "Private Stats Game",
                                    "playtime_forever": 50,
                                    "rtime_last_played": 1732500000,
                                    "has_community_visible_stats": true
                                }
                            ]
                        }
                    }))
                }
            }),
        )
        .route(
            "/ISteamUserStats/GetSchemaForGame/v0002/",
            get(|AxumQuery(params): AxumQuery<HashMap<String, String>>| async move {
                let appid = params.get("appid").map(String::as_str).unwrap_or("");
                if appid == "1086940" {
                    (
                        StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "game": {
                                "gameName": "Baldur's Gate 3",
                                "availableGameStats": {
                                    "achievements": [
                                        {
                                            "name": "BG3_HERO",
                                            "displayName": "Hero of the Gate",
                                            "description": "Save Baldur's Gate",
                                            "hidden": 0
                                        },
                                        {
                                            "name": "BG3_SECRET",
                                            "displayName": "Dark Urge",
                                            "hidden": 1
                                        }
                                    ]
                                }
                            }
                        })),
                    )
                } else {
                    (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({})))
                }
            }),
        )
        .route(
            "/ISteamUserStats/GetPlayerAchievements/v0001/",
            get(|AxumQuery(params): AxumQuery<HashMap<String, String>>| async move {
                let appid = params.get("appid").map(String::as_str).unwrap_or("");
                if appid == "1086940" {
                    (
                        StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "playerstats": {
                                "steamID": "76561198423209668",
                                "gameName": "Baldur's Gate 3",
                                "success": true,
                                "achievements": [
                                    { "apiname": "BG3_HERO", "achieved": 1, "unlocktime": 1732000100 },
                                    { "apiname": "BG3_SECRET", "achieved": 0, "unlocktime": 0 }
                                ]
                            }
                        })),
                    )
                } else {
                    (
                        StatusCode::FORBIDDEN,
                        axum::Json(serde_json::json!({
                            "playerstats": {
                                "success": false,
                                "error": "Profile is not public"
                            }
                        })),
                    )
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("steam_sync_test.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: "sync-token".to_string(),
        admin_password: Some("admin-pass-123".to_string()),
        db_path: db_path.clone(),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        steam_api_key: Some("mock-steam-key".to_string()),
        steam_id: "76561198423209668".to_string(),
        steam_sync_cooldown_secs: 300,
        steam_api_base_url: format!("http://{}", mock_addr),
        ..ServerConfig::default()
    };

    // Seed DB with DARK SOULS III (5400m) + Palworld (2400m)
    let state = Arc::new(RwLock::new(AppState::with_database(&config, create_test_db())));
    let app = create_app(state.clone(), static_dir);
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;

    // 1. Trigger Steam sync inline via ?wait=true
    let sync_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/steam?wait=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_res.status(), StatusCode::OK);
    let sync_bytes = sync_res.into_body().collect().await.unwrap().to_bytes();
    let sync_json: serde_json::Value = serde_json::from_slice(&sync_bytes).unwrap();
    assert_eq!(sync_json["status"], "completed");
    assert_eq!(sync_json["games_fetched"], 3);
    assert_eq!(sync_json["games_with_trophies"], 1);
    assert_eq!(sync_json["achievements_skipped_or_private"], 2);
    assert_eq!(sync_json["total_games_in_db"], 4); // 374320 + palworld + BG3 + private game
    assert_eq!(owned_calls.load(Ordering::SeqCst), 1);

    // 2. Verify SQLite games, trophies, and metadata tables
    let games_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let games_bytes = games_res.into_body().collect().await.unwrap().to_bytes();
    let games: Vec<serde_json::Value> = serde_json::from_slice(&games_bytes).unwrap();
    assert_eq!(games.len(), 4);

    // DARK SOULS III preserved
    let ds3 = games.iter().find(|g| g["id"] == "374320").unwrap();
    assert_eq!(ds3["playtime_minutes"], 5400);

    // Palworld playtime protected at MAX(2400, 100) = 2400, last_played imported from Steam rtime_last_played
    let pw = games.iter().find(|g| g["appid"] == "1623730").unwrap();
    assert_eq!(pw["playtime_minutes"], 2400);
    assert_eq!(pw["last_played"], 1732600000);

    // BG3 last_played imported & persisted
    let bg3 = games.iter().find(|g| g["appid"] == "1086940").unwrap();
    assert_eq!(bg3["last_played"], 1732700000);

    // Single game endpoint returns last_played
    let bg3_detail_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/games/1086940")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bg3_detail_res.status(), StatusCode::OK);
    let bg3_detail_bytes = bg3_detail_res.into_body().collect().await.unwrap().to_bytes();
    let bg3_detail: serde_json::Value = serde_json::from_slice(&bg3_detail_bytes).unwrap();
    assert_eq!(bg3_detail["last_played"], 1732700000);

    // BG3 trophies ingested with empty grade (no Bronze/Silver/Gold/Platinum tiers)
    let bg3_trophies_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/games/1086940/trophies")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bg3_trophies_bytes = bg3_trophies_res.into_body().collect().await.unwrap().to_bytes();
    let bg3_trophies: Vec<serde_json::Value> = serde_json::from_slice(&bg3_trophies_bytes).unwrap();
    assert_eq!(bg3_trophies.len(), 2);
    assert_eq!(bg3_trophies[0]["id"], "BG3_HERO");
    assert_eq!(bg3_trophies[0]["grade"], "");
    assert_eq!(bg3_trophies[0]["unlocked"], true);
    assert_eq!(bg3_trophies[0]["unlocked_time"], 1732000100);
    assert_eq!(bg3_trophies[1]["id"], "BG3_SECRET");
    assert_eq!(bg3_trophies[1]["grade"], "");
    assert_eq!(bg3_trophies[1]["unlocked"], false);

    // Metadata table persisted
    {
        let conn = trophyvault_core::db::open_or_create_db(&db_path).unwrap();
        let meta = trophyvault_core::db::get_all_user_metadata(&conn, 1).unwrap();
        assert_eq!(meta.get("last_steam_sync_status").map(String::as_str), Some("ok"));
        assert!(meta.contains_key("last_steam_sync_at"));
        assert_eq!(meta.get("steam_persona_name").map(String::as_str), Some("MohandL3G"));
    }

    // 3. F5 / Repeat POST /api/sync/steam hits cooldown and does NOT call Valve API again!
    let cooldown_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/steam")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cooldown_res.status(), StatusCode::OK);
    let cd_bytes = cooldown_res.into_body().collect().await.unwrap().to_bytes();
    let cd_json: serde_json::Value = serde_json::from_slice(&cd_bytes).unwrap();
    assert_eq!(cd_json["status"], "cooldown");
    assert!(cd_json["cooldown_remaining_secs"].as_u64().unwrap() > 0);
    assert_eq!(owned_calls.load(Ordering::SeqCst), 1);

    // 4. force=true without admin auth -> 401
    let force_unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/steam?force=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(force_unauth.status(), StatusCode::UNAUTHORIZED);

    // 5. force=true with admin session auth + non-blocking mode -> 202 Accepted
    let force_auth = app
        .oneshot(
            Request::builder()
                .uri("/api/sync/steam?force=true")
                .method("POST")
                .header(header::COOKIE, admin_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(force_auth.status(), StatusCode::ACCEPTED);
    let force_bytes = force_auth.into_body().collect().await.unwrap().to_bytes();
    let force_json: serde_json::Value = serde_json::from_slice(&force_bytes).unwrap();
    assert_eq!(force_json["status"], "started");
}

#[tokio::test]
async fn test_recomplauncher_sync_mock_server_monotonic_and_steam_preserved() {
    use axum::extract::Query as AxumQuery;
    use axum::routing::get;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let fetch_calls = Arc::new(AtomicUsize::new(0));
    let fetch_calls_clone = Arc::clone(&fetch_calls);
    let second_phase = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let second_phase_clone = Arc::clone(&second_phase);

    let mock_router = axum::Router::new().route(
        "/api/profile.php",
        get(move |AxumQuery(params): AxumQuery<HashMap<String, String>>| {
            let calls = Arc::clone(&fetch_calls_clone);
            let phase2 = Arc::clone(&second_phase_clone);
            async move {
                if params.get("a").map(String::as_str) != Some("card")
                    || params.get("name").map(String::as_str) != Some("MohandL3G")
                {
                    return (
                        StatusCode::NOT_FOUND,
                        axum::Json(serde_json::json!({ "ok": false, "error": "Not found" })),
                    );
                }
                calls.fetch_add(1, Ordering::SeqCst);

                let is_phase2 = phase2.load(Ordering::SeqCst);
                let mm_secs = if is_phase2 { 3600 } else { 25200 }; // 60m vs 420m
                let mm_last = if is_phase2 { 1700000000u64 } else { 1735000000u64 };
                let mm_unlocked = if is_phase2 { 5 } else { 18 };
                let mm_cover = if is_phase2 {
                    serde_json::Value::Null
                } else {
                    serde_json::json!("/projects/mmrecomp/cover.jpg")
                };

                (
                    StatusCode::OK,
                    axum::Json(serde_json::json!({
                        "ok": true,
                        "card": {
                            "user": { "username": "MohandL3G" },
                            "showcase": [
                                {
                                    "id": "mmrecomp",
                                    "name": "Zelda: Majora's Mask Recompiled",
                                    "unlocked": mm_unlocked,
                                    "total": 20,
                                    "mastered": false,
                                    "secs": mm_secs,
                                    "last": mm_last,
                                    "cover": mm_cover
                                }
                            ],
                            "played_games": [
                                {
                                    "id": "unleashed",
                                    "title": "Sonic Unleashed Recompiled",
                                    "achievements": 30,
                                    "total": 30,
                                    "mastered": true,
                                    "played": 5700,
                                    "last_played": 1734000000u64
                                }
                            ]
                        }
                    })),
                )
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("recomplauncher_sync_test.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: "sync-token".to_string(),
        admin_password: Some("admin-pass-123".to_string()),
        db_path: db_path.clone(),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        recomplauncher_api_base_url: format!("http://{}", mock_addr),
        ..ServerConfig::default()
    };

    // Seed DB with Steam games (DARK SOULS III + Palworld)
    let state = Arc::new(RwLock::new(AppState::with_database(&config, create_test_db())));
    let app = create_app(state, static_dir);
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;

    // 1. Before configuration: POST /api/sync/recomplauncher -> not_configured
    let unconf_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/recomplauncher?wait=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unconf_res.status(), StatusCode::OK);
    let unconf_json: serde_json::Value = serde_json::from_slice(
        &unconf_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(unconf_json["status"], "not_configured");

    // 2. Configure RecompLauncher username via PUT /api/settings
    let settings_payload = serde_json::json!({
        "recomplauncher_username": "MohandL3G"
    });
    let settings_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(settings_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(settings_res.status(), StatusCode::OK);

    // 3. Trigger RecompLauncher sync inline via ?wait=true
    let sync_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/recomplauncher?wait=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_res.status(), StatusCode::OK);
    let sync_json: serde_json::Value = serde_json::from_slice(
        &sync_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(sync_json["status"], "completed");
    assert_eq!(sync_json["games_fetched"], 2);
    assert_eq!(sync_json["games_upserted"], 2);
    assert_eq!(sync_json["total_games_in_db"], 4); // 2 Steam + 2 RecompLauncher
    assert_eq!(fetch_calls.load(Ordering::SeqCst), 1);

    // 4. Verify /api/games returns RecompLauncher entries + untouched Steam entries
    let games_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let games: Vec<serde_json::Value> = serde_json::from_slice(
        &games_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(games.len(), 4);

    let ds3 = games.iter().find(|g| g["id"] == "374320").unwrap();
    assert_eq!(ds3["source"], "steam");
    assert_eq!(ds3["playtime_minutes"], 5400);

    let mm = games.iter().find(|g| g["id"] == "recomp:mmrecomp").unwrap();
    assert_eq!(mm["source"], "recomplauncher");
    assert_eq!(mm["platform"], "Recomp");
    assert!(mm["appid"].is_null());
    assert_eq!(mm["playtime_minutes"], 420);
    assert_eq!(mm["last_played"], 1735000000);
    assert_eq!(mm["unlocked"], 18);
    assert_eq!(mm["total"], 20);
    assert_eq!(mm["pct"], 90);
    assert_eq!(mm["platinum"], false);
    assert_eq!(
        mm["cover_url"],
        format!("http://{}/projects/mmrecomp/cover.jpg", mock_addr)
    );

    let sonic = games.iter().find(|g| g["id"] == "recomp:unleashed").unwrap();
    assert_eq!(sonic["source"], "recomplauncher");
    assert_eq!(sonic["platform"], "Recomp");
    assert_eq!(sonic["playtime_minutes"], 95);
    assert_eq!(sonic["platinum"], true);

    // 5. Repeat call hits cooldown and does NOT call mock server again
    let cd_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/recomplauncher")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cd_res.status(), StatusCode::OK);
    let cd_json: serde_json::Value = serde_json::from_slice(
        &cd_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(cd_json["status"], "cooldown");
    assert_eq!(fetch_calls.load(Ordering::SeqCst), 1);

    // 6. force=true without admin auth -> 401
    let force_unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/recomplauncher?force=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(force_unauth.status(), StatusCode::UNAUTHORIZED);

    // 7. Phase 2: force=true with lower values preserves monotonic high watermarks
    second_phase.store(true, Ordering::SeqCst);
    let force_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/recomplauncher?force=true&wait=true")
                .method("POST")
                .header(header::COOKIE, admin_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(force_res.status(), StatusCode::OK);
    assert_eq!(fetch_calls.load(Ordering::SeqCst), 2);

    let games_res2 = app
        .clone()
        .oneshot(Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let games2: Vec<serde_json::Value> = serde_json::from_slice(
        &games_res2.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    let mm2 = games2.iter().find(|g| g["id"] == "recomp:mmrecomp").unwrap();
    assert_eq!(mm2["playtime_minutes"], 420);
    assert_eq!(mm2["last_played"], 1735000000);
    assert_eq!(mm2["unlocked"], 18);
    assert!(mm2["cover_url"]
        .as_str()
        .unwrap()
        .ends_with("/projects/mmrecomp/cover.jpg"));

    // 8. Verify GET /api/stats exposes external profile links and GET /api/settings reflects RecompLauncher telemetry
    let stats_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/stats").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let stats_json: serde_json::Value = serde_json::from_slice(
        &stats_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(stats_json["links"]["steam_url"], "");
    assert_eq!(
        stats_json["links"]["recomplauncher_url"],
        "https://recomplauncher.com/achievements/u/MohandL3G"
    );

    let get_settings_res = app
        .oneshot(Request::builder().uri("/api/settings").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let settings_json: serde_json::Value = serde_json::from_slice(
        &get_settings_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(settings_json["recomplauncher"]["configured"], true);
    assert_eq!(settings_json["recomplauncher"]["last_sync_status"], "ok");
    assert!(settings_json["recomplauncher"]["last_sync_at"].as_u64().is_some());
    assert!(settings_json["recomplauncher"]["last_sync_message"]
        .as_str()
        .unwrap()
        .contains("Synced 2 RecompLauncher games"));
}

#[tokio::test]
async fn test_cloudredirect_s3_sync_mock_server_monotonic_and_family_shared() {
    use axum::extract::Query as AxumQuery;
    use axum::routing::get;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let s3_master_calls = Arc::new(AtomicUsize::new(0));
    let s3_master_calls_clone = Arc::clone(&s3_master_calls);

    let mock_router = axum::Router::new()
        .route(
            "/cloudredirect/462943940/0/stats.json",
            get(move |headers: axum::http::HeaderMap| {
                let calls = Arc::clone(&s3_master_calls_clone);
                async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if !auth.starts_with("AWS4-HMAC-SHA256 ") {
                        return (
                            StatusCode::FORBIDDEN,
                            axum::Json(serde_json::json!({ "error": "Missing SigV4" })),
                        );
                    }
                    calls.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "374320": {
                                "playtime": {
                                    "minutes_forever": 120,
                                    "last_played": 1740000000
                                },
                                "achievements": []
                            },
                            "2005010": {
                                "playtime": {
                                    "minutes_forever": 1606,
                                    "last_played": 1740500000
                                },
                                "achievements": [
                                    {
                                        "stat_id": 1,
                                        "bits": 2,
                                        "unlock_times": [0, 1740500100],
                                        "names": ["Purge", "Chain Sword"]
                                    },
                                    {
                                        "stat_id": 2,
                                        "bits": 1,
                                        "unlock_times": [1740500200],
                                        "names": ["Emperor Protects"]
                                    }
                                ]
                            },
                            "3017860": {
                                "playtime": {
                                    "minutes_forever": 1686,
                                    "last_played": 1741000000
                                },
                                "achievements": [
                                    {
                                        "bits": 3,
                                        "unlock_times": [1740999000, 1740999500]
                                    }
                                ]
                            },
                            "999000": {
                                "playtime": {
                                    "minutes_forever": 0,
                                    "last_played": 0
                                },
                                "achievements": []
                            }
                        })),
                    )
                }
            }),
        )
        .route(
            "/cloudredirect/462943940/3017860/stats.json",
            get(|| async {
                (
                    StatusCode::OK,
                    axum::Json(serde_json::json!({
                        "achievements": [
                            {
                                "bits": 3,
                                "unlock_times": [1740999000, 1740999500]
                            }
                        ]
                    })),
                )
            }),
        )
        .route(
            "/ISteamUserStats/GetSchemaForGame/v0002/",
            get(|AxumQuery(params): AxumQuery<HashMap<String, String>>| async move {
                match params.get("appid").map(String::as_str) {
                    Some("3017860") => axum::Json(serde_json::json!({
                        "game": {
                            "gameName": "DOOM: The Dark Ages",
                            "availableGameStats": {
                                "achievements": [
                                    { "name": "ACH_1", "displayName": "First Blood", "description": "Defeat first demon" },
                                    { "name": "ACH_2", "displayName": "Shield Bash", "description": "Master the Shield Saw" },
                                    { "name": "ACH_3", "displayName": "Slayer", "description": "Beat campaign" }
                                ]
                            }
                        }
                    })),
                    Some("2005010") => axum::Json(serde_json::json!({
                        "game": {
                            "gameName": "Warhammer 40,000 Boltgun",
                            "availableGameStats": {
                                "achievements": (0..33).map(|i| {
                                    let disp = match i {
                                        0 => "Purge".to_string(),
                                        1 => "Chain Sword".to_string(),
                                        32 => "Emperor Protects".to_string(),
                                        _ => format!("Boltgun {}", i),
                                    };
                                    serde_json::json!({ "name": format!("BG_{}", i), "displayName": disp, "description": "Desc" })
                                }).collect::<Vec<_>>()
                            }
                        }
                    })),
                    _ => axum::Json(serde_json::json!({})),
                }
            }),
        )
        .route(
            "/api/appdetails",
            get(|AxumQuery(params): AxumQuery<HashMap<String, String>>| async move {
                let appid = params.get("appids").cloned().unwrap_or_default();
                if appid == "3017860" {
                    axum::Json(serde_json::json!({
                        "3017860": {
                            "success": true,
                            "data": {
                                "name": "DOOM: The Dark Ages",
                                "header_image": "https://cdn.example.com/doom_tda.jpg"
                            }
                        }
                    }))
                } else {
                    axum::Json(serde_json::json!({}))
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("cloudredirect_sync_test.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: "sync-token".to_string(),
        admin_password: Some("admin-pass-123".to_string()),
        db_path: db_path.clone(),
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        steam_api_base_url: format!("http://{}", mock_addr),
        steam_store_base_url: format!("http://{}", mock_addr),
        ..ServerConfig::default()
    };

    // Seed existing Steam DB + empty-trophies stub (2005010 Boltgun) to test schema backfill
    let mut seed_db = create_test_db();
    seed_db.games.insert(
        "2005010".to_string(),
        SavedGameEntry {
            id: "2005010".to_string(),
            name: "Warhammer 40,000 Boltgun".to_string(),
            platform: "Steam".to_string(),
            appid: Some("2005010".to_string()),
            unlocked: 2,
            total: 33,
            pct: 6,
            platinum: false,
            base_playtime_minutes: 0,
            playtime_minutes: 1500,
            last_played: None,
            source: "steam".to_string(),
            last_scanned: 1730000000,
            cover_url: None,
            trophies: Vec::new(),
        },
    );
    let state = Arc::new(RwLock::new(AppState::with_database(&config, seed_db)));
    let app = create_app(state, static_dir);
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;

    // 1. Before configuration -> not_configured
    let unconf_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/cloudredirect?wait=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unconf_res.status(), StatusCode::OK);
    let unconf_json: serde_json::Value = serde_json::from_slice(
        &unconf_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(unconf_json["status"], "not_configured");

    // 2. Configure CloudRedirect S3 + Steam key via PUT /api/settings
    let settings_payload = serde_json::json!({
        "steam_api_key": "mock-steam-key",
        "cloudredirect_s3_endpoint": format!("http://{}", mock_addr),
        "cloudredirect_s3_bucket": "cloudredirect",
        "cloudredirect_account_id": "462943940",
        "cloudredirect_s3_access_key": "test-ak",
        "cloudredirect_s3_secret_key": "test-sk"
    });
    let settings_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie)
                .body(Body::from(settings_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(settings_res.status(), StatusCode::OK);

    // 3. Trigger CloudRedirect sync inline
    let sync_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/cloudredirect?wait=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_res.status(), StatusCode::OK);
    let sync_json: serde_json::Value = serde_json::from_slice(
        &sync_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(sync_json["status"], "completed");
    assert_eq!(sync_json["games_merged"], 3); // 374320 + existing empty-manifest 2005010 + new 3017860; 999000 ignored
    assert_eq!(s3_master_calls.load(Ordering::SeqCst), 1);

    // 4. Verify monotonic merge & newly resolved Family-shared Steam game (3017860) + backfilled Boltgun (2005010)
    let games_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/games").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let games: Vec<serde_json::Value> = serde_json::from_slice(
        &games_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(games.len(), 4); // 3 seeded + DOOM: The Dark Ages

    let boltgun_trophies_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/games/2005010/trophies")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let boltgun_trophies: Vec<serde_json::Value> = serde_json::from_slice(
        &boltgun_trophies_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(boltgun_trophies.len(), 33);
    assert!(boltgun_trophies.iter().any(|t| t["name"] == "Chain Sword" && t["unlocked"] == true && t["unlocked_time"] == 1740500100));
    assert!(boltgun_trophies.iter().any(|t| t["name"] == "Emperor Protects" && t["unlocked"] == true && t["unlocked_time"] == 1740500200));

    let ds3 = games.iter().find(|g| g["id"] == "374320").unwrap();
    // Playtime must stay monotonic 5400 (never reduced to 120), last_played upgraded to 1740000000
    assert_eq!(ds3["playtime_minutes"], 5400);
    assert_eq!(ds3["last_played"], 1740000000);

    let doom = games.iter().find(|g| g["id"] == "3017860").unwrap();
    assert_eq!(doom["name"], "DOOM: The Dark Ages");
    assert_eq!(doom["platform"], "Steam");
    assert_eq!(doom["source"], "cloudredirect");
    assert_eq!(doom["playtime_minutes"], 1686);
    assert_eq!(doom["last_played"], 1741000000);
    assert_eq!(doom["unlocked"], 2);
    assert_eq!(doom["total"], 3);
    assert_eq!(doom["pct"], 66);
    assert_eq!(doom["cover_url"], "https://cdn.example.com/doom_tda.jpg");

    // 5. Repeat call hits cooldown
    let cd_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/cloudredirect")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let cd_json: serde_json::Value = serde_json::from_slice(
        &cd_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(cd_json["status"], "cooldown");

    // 6. Verify settings reflect CloudRedirect sync ok
    let get_settings_res = app
        .oneshot(Request::builder().uri("/api/settings").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let settings_json: serde_json::Value = serde_json::from_slice(
        &get_settings_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(settings_json["cloudredirect"]["configured"], true);
    assert_eq!(settings_json["cloudredirect"]["last_sync_status"], "ok");
    assert!(settings_json["cloudredirect"]["last_sync_at"].as_u64().is_some());
}

#[tokio::test]
async fn test_steam_backfills_missing_manifests_for_unowned_db_entries() {
    use axum::extract::Query as AxumQuery;
    use axum::routing::get;

    let mock_router = axum::Router::new()
        .route(
            "/ISteamUser/GetPlayerSummaries/v0002/",
            get(|| async { axum::Json(serde_json::json!({ "response": { "players": [] } })) }),
        )
        .route(
            "/IPlayerService/GetOwnedGames/v0001/",
            get(|| async { axum::Json(serde_json::json!({ "response": { "games": [] } })) }),
        )
        .route(
            "/ISteamUserStats/GetSchemaForGame/v0002/",
            get(|AxumQuery(params): AxumQuery<HashMap<String, String>>| async move {
                match params.get("appid").map(String::as_str) {
                    Some("1623730") => axum::Json(serde_json::json!({
                        "game": {
                            "availableGameStats": {
                                "achievements": [
                                    { "name": "PAL_1", "displayName": "Catch a Pal", "description": "Caught first Pal" },
                                    { "name": "PAL_2", "displayName": "Master Tamer", "description": "Reached level 50" }
                                ]
                            }
                        }
                    })),
                    _ => axum::Json(serde_json::json!({})),
                }
            }),
        )
        .route(
            "/ISteamUserStats/GetPlayerAchievements/v0001/",
            get(|AxumQuery(params): AxumQuery<HashMap<String, String>>| async move {
                if params.get("appid").map(String::as_str) == Some("1623730") {
                    axum::Json(serde_json::json!({
                        "playerstats": {
                            "success": true,
                            "achievements": [
                                { "apiname": "PAL_1", "achieved": 1, "unlocktime": 1742000000 },
                                { "apiname": "PAL_2", "achieved": 0, "unlocktime": 0 }
                            ]
                        }
                    }))
                } else {
                    axum::Json(serde_json::json!({ "playerstats": { "success": false } }))
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_router).await;
    });

    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("steam_backfill_test.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: "sync-token".to_string(),
        admin_password: Some("admin-pass-123".to_string()),
        db_path,
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        steam_api_base_url: format!("http://{}", mock_addr),
        ..ServerConfig::default()
    };

    let state = Arc::new(RwLock::new(AppState::with_database(&config, create_test_db())));
    let app = create_app(state, static_dir);
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;

    let set_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie)
                .body(Body::from(
                    serde_json::json!({
                        "steam_api_key": "mock-key",
                        "steam_id": "76561198423209668"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(set_res.status(), StatusCode::OK);

    let sync_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/steam?wait=true")
                .method("POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sync_res.status(), StatusCode::OK);

    let trophies_res = app
        .oneshot(
            Request::builder()
                .uri("/api/games/palworld/trophies")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let trophies: Vec<serde_json::Value> = serde_json::from_slice(
        &trophies_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(trophies.len(), 2);
    assert_eq!(trophies[0]["name"], "Catch a Pal");
    assert_eq!(trophies[0]["unlocked"], true);
    assert_eq!(trophies[0]["unlocked_time"], 1742000000);
    assert_eq!(trophies[1]["unlocked"], false);
}

#[tokio::test]
async fn test_security_headers_and_cors_scoping() {
    let (app, _temp, _key) = setup_test_app();

    let stats_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/stats")
                .method("GET")
                .header(header::ORIGIN, "https://example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stats_res.status(), StatusCode::OK);
    let h = stats_res.headers();
    assert_eq!(h.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
    assert_eq!(h.get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
    assert_eq!(h.get(header::REFERRER_POLICY).unwrap(), "strict-origin-when-cross-origin");
    assert!(h.get(header::CONTENT_SECURITY_POLICY).is_some());
    assert_eq!(h.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(), "*");

    let settings_res = app
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::ORIGIN, "https://evil.example")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(settings_res.status(), StatusCode::UNAUTHORIZED);
    assert!(settings_res.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
}

#[tokio::test]
async fn test_settings_redaction_and_input_validation() {
    let (app, _temp, _key) = setup_test_app();
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;

    // Reject javascript: profile URL
    let bad_url = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(
                    serde_json::json!({ "steam_profile_url": "javascript:alert(1)" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_url.status(), StatusCode::BAD_REQUEST);

    // Reject cloud metadata SSRF endpoint
    let bad_s3 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(
                    serde_json::json!({
                        "cloudredirect_s3_endpoint": "http://169.254.169.254/latest/meta-data"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_s3.status(), StatusCode::BAD_REQUEST);

    // Reject bucket traversal
    let bad_bucket = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(
                    serde_json::json!({ "cloudredirect_s3_bucket": "../secrets" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_bucket.status(), StatusCode::BAD_REQUEST);

    // Save valid LAN CloudRedirect settings (admin is allowed LAN S3 endpoints)
    let ok_save = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(
                    serde_json::json!({
                        "cloudredirect_s3_endpoint": "http://192.168.0.100:9000",
                        "cloudredirect_s3_bucket": "cloudredirect",
                        "cloudredirect_account_id": "462943940",
                        "cloudredirect_s3_access_key": "ak-test",
                        "cloudredirect_s3_secret_key": "sk-test"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_save.status(), StatusCode::OK);

    // Unauthenticated GET /api/settings redacts internal CloudRedirect details
    let pub_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let pub_json: serde_json::Value =
        serde_json::from_slice(&pub_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(pub_json["cloudredirect"]["configured"], true);
    assert_eq!(pub_json["cloudredirect"]["endpoint"], "");
    assert_eq!(pub_json["cloudredirect"]["bucket"], "");
    assert_eq!(pub_json["cloudredirect"]["account_id"], "");

    // Admin-authenticated GET /api/settings returns endpoint/bucket/account_id
    let admin_res = app
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("GET")
                .header(header::COOKIE, admin_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let admin_json: serde_json::Value =
        serde_json::from_slice(&admin_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(admin_json["cloudredirect"]["endpoint"], "http://192.168.0.100:9000");
    assert_eq!(admin_json["cloudredirect"]["bucket"], "cloudredirect");
    assert_eq!(admin_json["cloudredirect"]["account_id"], "462943940");
}

#[tokio::test]
async fn test_avatar_rejects_non_image_bytes() {
    let (app, _temp, _key) = setup_test_app();
    let admin_cookie = login_user_cookie(&app, "MohandL3G", "admin-pass-123").await;

    let svg_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/avatar")
                .method("POST")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from("<svg onload=alert(1)></svg>"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(svg_res.status(), StatusCode::BAD_REQUEST);

    let png_bytes: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00];
    let ok_res = app
        .oneshot(
            Request::builder()
                .uri("/api/avatar")
                .method("POST")
                .header(header::COOKIE, admin_cookie)
                .body(Body::from(png_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_admin_auth_rate_limiting() {
    let (app, _temp, _key) = setup_test_app();

    for i in 0..10 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/auth/login")
                    .method("POST")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("X-Real-IP", "203.0.113.42")
                    .body(Body::from(
                        serde_json::json!({
                            "username": "MohandL3G",
                            "password": "wrong-password"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "attempt {}", i);
    }

    let blocked = app
        .oneshot(
            Request::builder()
                .uri("/api/auth/login")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .header("X-Real-IP", "203.0.113.42")
                .body(Body::from(
                    serde_json::json!({
                        "username": "MohandL3G",
                        "password": "admin-pass-123"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn test_multi_user_setup_register_isolation_admin_and_lan_s3_policy() {
    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("multiuser_test.db");
    let static_dir = temp_dir.path().join("static");
    std::fs::create_dir_all(&static_dir).unwrap();
    std::fs::write(static_dir.join("index.html"), "<!doctype html><title>TrophyVault</title>").unwrap();

    let config = ServerConfig {
        port: 5050,
        api_key: String::new(),
        admin_password: None,
        db_path,
        avatar_path: temp_dir.path().join("avatar.png"),
        static_dir: static_dir.clone(),
        ..ServerConfig::default()
    };

    let state = Arc::new(RwLock::new(AppState::new(&config)));
    let app = create_app(state, static_dir);

    // 1. Fresh empty DB starts in setup_required mode
    let me_res = app
        .clone()
        .oneshot(Request::builder().uri("/api/auth/me").method("GET").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(me_res.status(), StatusCode::OK);
    let me_json: serde_json::Value =
        serde_json::from_slice(&me_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(me_json["setup_required"], true);
    assert!(me_json["user"].is_null());

    // 2. First-time Admin setup -> 201 Created, duplicate setup -> 409 Conflict
    let setup_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/setup")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "username": "AdminHero",
                        "password": "AdminPassword123!",
                        "display_name": "Admin Hero"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(setup_res.status(), StatusCode::CREATED);
    let admin_cookie = setup_res
        .headers()
        .get(header::SET_COOKIE)
        .expect("setup cookie")
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let dup_setup = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/setup")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "username": "RogueAdmin",
                        "password": "AdminPassword123!"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dup_setup.status(), StatusCode::CONFLICT);

    // 3. Default registration mode is closed -> register fails with 403
    let closed_reg = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/register")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "username": "hunter2",
                        "password": "UserPassword123!"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(closed_reg.status(), StatusCode::FORBIDDEN);

    // 4. Switch to invite mode, generate single-use invite, require & consume it
    let mode_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(
                    serde_json::json!({ "registration_mode": "invite" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mode_res.status(), StatusCode::OK);

    let inv_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/invites")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie.clone())
                .body(Body::from(
                    serde_json::json!({ "label": "friend", "max_uses": 1 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(inv_res.status(), StatusCode::CREATED);
    let inv_json: serde_json::Value =
        serde_json::from_slice(&inv_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let invite_code = inv_json["invite_code"].as_str().unwrap().to_string();

    // Missing invite -> 403
    let missing_inv_reg = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/register")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "username": "hunter2",
                        "password": "UserPassword123!"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_inv_reg.status(), StatusCode::FORBIDDEN);

    // Valid invite -> 201 Created
    let ok_reg = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/register")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "username": "hunter2",
                        "password": "UserPassword123!",
                        "display_name": "Hunter Two",
                        "invite_code": invite_code
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_reg.status(), StatusCode::CREATED);
    let user_cookie = ok_reg
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // Consumed invite cannot be reused -> 403
    let reuse_reg = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/register")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "username": "hunter3",
                        "password": "UserPassword123!",
                        "invite_code": invite_code
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reuse_reg.status(), StatusCode::FORBIDDEN);

    // Open registration mode allows third user without invite
    let open_mode = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, admin_cookie)
                .body(Body::from(
                    serde_json::json!({ "registration_mode": "open" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(open_mode.status(), StatusCode::OK);

    let open_reg = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/auth/register")
                .method("POST")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "username": "hunter3",
                        "password": "UserPassword123!"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(open_reg.status(), StatusCode::CREATED);

    // 5. Non-admin gets 403 on /api/admin/settings and cannot save LAN S3 endpoint when disabled
    let user_admin_res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/settings")
                .method("GET")
                .header(header::COOKIE, user_cookie.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(user_admin_res.status(), StatusCode::FORBIDDEN);

    let user_lan_s3 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/settings")
                .method("PUT")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, user_cookie)
                .body(Body::from(
                    serde_json::json!({
                        "cloudredirect_s3_endpoint": "http://192.168.0.100:9000"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(user_lan_s3.status(), StatusCode::BAD_REQUEST);

    // 6. Per-user showcase & SPA routing work; unknown user returns 404
    let u_games = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/u/hunter2/games")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(u_games.status(), StatusCode::OK);

    let u_svg = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/u/hunter2/passport.svg")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(u_svg.status(), StatusCode::OK);

    let u_spa = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/u/hunter2")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(u_spa.status(), StatusCode::OK);

    let unknown_user = app
        .oneshot(
            Request::builder()
                .uri("/api/games?user=unknown_hunter")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unknown_user.status(), StatusCode::NOT_FOUND);
}

