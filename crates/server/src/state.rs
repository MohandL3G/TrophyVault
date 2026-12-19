use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tokio::sync::RwLock;
use trophyvault_core::db::{
    apply_user_metadata_batch, count_users, get_all_metadata, get_all_server_settings,
    get_all_user_metadata, has_legacy_single_user_data, list_users,
    load_library_database_from_sqlite, load_user_library_database, migrate_json_to_sqlite_if_needed,
    migrate_legacy_data_to_admin, open_or_create_db, purge_user_library_database,
    save_user_library_database, set_server_setting, UserRecord,
};
use trophyvault_core::storage::{DatabasePreferences, LibraryDatabase};

pub const DEFAULT_STEAM_ID: &str = "76561198423209668";
pub const DEFAULT_STEAM_SYNC_COOLDOWN_SECS: u64 = 300;
pub const DEFAULT_STEAM_API_BASE_URL: &str = "https://api.steampowered.com";
pub const DEFAULT_STEAM_STORE_BASE_URL: &str = "https://store.steampowered.com";
pub const DEFAULT_RECOMPLAUNCHER_API_BASE_URL: &str = "https://recompstore.com";
pub const DEFAULT_CLOUDREDIRECT_S3_ENDPOINT: &str = "http://192.168.0.100:9000";
pub const DEFAULT_CLOUDREDIRECT_S3_BUCKET: &str = "cloudredirect";
pub const DEFAULT_CLOUDREDIRECT_ACCOUNT_ID: &str = "462943940";

pub mod meta_keys {
    pub const PROFILE_USERNAME: &str = "profile_username";
    pub const PROFILE_SLOGAN: &str = "profile_slogan";
    pub const STEAM_PROFILE_URL: &str = "steam_profile_url";
    pub const RECOMPLAUNCHER_PROFILE_URL: &str = "recomplauncher_profile_url";
    pub const STEAM_API_KEY: &str = "steam_api_key";
    pub const STEAM_ID: &str = "steam_id";
    pub const STEAM_SYNC_COOLDOWN_SECS: &str = "steam_sync_cooldown_secs";
    pub const RECOMPLAUNCHER_USERNAME: &str = "recomplauncher_username";
    pub const LAST_RECOMPLAUNCHER_SYNC_AT: &str = "last_recomplauncher_sync_at";
    pub const LAST_RECOMPLAUNCHER_SYNC_STATUS: &str = "last_recomplauncher_sync_status";
    pub const LAST_RECOMPLAUNCHER_SYNC_MESSAGE: &str = "last_recomplauncher_sync_message";
    pub const CLOUDREDIRECT_S3_ENDPOINT: &str = "cloudredirect_s3_endpoint";
    pub const CLOUDREDIRECT_S3_BUCKET: &str = "cloudredirect_s3_bucket";
    pub const CLOUDREDIRECT_ACCOUNT_ID: &str = "cloudredirect_account_id";
    pub const CLOUDREDIRECT_S3_ACCESS_KEY: &str = "cloudredirect_s3_access_key";
    pub const CLOUDREDIRECT_S3_SECRET_KEY: &str = "cloudredirect_s3_secret_key";
    pub const LAST_CLOUDREDIRECT_SYNC_AT: &str = "last_cloudredirect_sync_at";
    pub const LAST_CLOUDREDIRECT_SYNC_STATUS: &str = "last_cloudredirect_sync_status";
    pub const LAST_CLOUDREDIRECT_SYNC_MESSAGE: &str = "last_cloudredirect_sync_message";
    pub const LAST_STEAM_SYNC_AT: &str = "last_steam_sync_at";
    pub const LAST_STEAM_SYNC_STATUS: &str = "last_steam_sync_status";
    pub const LAST_STEAM_SYNC_MESSAGE: &str = "last_steam_sync_message";
    pub const STEAM_PERSONA_NAME: &str = "steam_persona_name";
    pub const STEAM_AVATAR_URL: &str = "steam_avatar_url";
    pub const LEGACY_RECOMPVAULT_API_URL: &str = "recompvault_api_url";
    pub const LEGACY_RECOMPVAULT_API_KEY: &str = "recompvault_api_key";
    pub const LEGACY_CLOUDREDIRECT_API_URL: &str = "cloudredirect_api_url";
    pub const LEGACY_CLOUDREDIRECT_API_KEY: &str = "cloudredirect_api_key";
}

pub mod server_setting_keys {
    pub const REGISTRATION_MODE: &str = "registration_mode";
    pub const DEFAULT_USERNAME: &str = "default_username";
    pub const ALLOW_USER_LAN_S3: &str = "allow_user_lan_s3";
}

/// Returns the current Unix timestamp in seconds.
pub fn current_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Resolves a DB path to its SQLite `.db` path if it has `.json` extension.
pub fn resolve_sqlite_path(path: &Path) -> PathBuf {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
    {
        path.with_extension("db")
    } else {
        path.to_path_buf()
    }
}

/// Finds a potential JSON database file to migrate from if SQLite database is empty/new.
pub fn find_migration_json_candidate(original_path: &Path, sqlite_path: &Path) -> Option<PathBuf> {
    if original_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
        && original_path.exists()
    {
        return Some(original_path.to_path_buf());
    }

    let candidate = sqlite_path.with_extension("json");
    if candidate.exists() && candidate != sqlite_path {
        return Some(candidate);
    }

    if let Some(parent) = sqlite_path.parent() {
        let parent_json = if parent.as_os_str().is_empty() {
            PathBuf::from("library_database.json")
        } else {
            parent.join("library_database.json")
        };
        if parent_json.exists() && parent_json != sqlite_path {
            return Some(parent_json);
        }
    }

    None
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub port: u16,
    pub api_key: String,
    pub admin_password: Option<String>,
    pub default_admin_username: String,
    pub username: Option<String>,
    pub slogan: Option<String>,
    pub db_path: PathBuf,
    pub avatar_path: PathBuf,
    pub static_dir: PathBuf,
    pub steam_profile_url: Option<String>,
    pub recomplauncher_profile_url: Option<String>,
    pub steam_api_key: Option<String>,
    pub steam_id: String,
    pub steam_sync_cooldown_secs: u64,
    pub steam_api_base_url: String,
    pub steam_store_base_url: String,
    pub recomplauncher_api_base_url: String,
    pub recomplauncher_username: Option<String>,
    pub cloudredirect_s3_endpoint: Option<String>,
    pub cloudredirect_s3_bucket: Option<String>,
    pub cloudredirect_account_id: Option<String>,
    pub cloudredirect_s3_access_key: Option<String>,
    pub cloudredirect_s3_secret_key: Option<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: 5050,
            api_key: String::new(),
            admin_password: None,
            default_admin_username: "MohandL3G".to_string(),
            username: None,
            slogan: None,
            db_path: PathBuf::from("./data/trophyvault.db"),
            avatar_path: PathBuf::from("./data/avatar.png"),
            static_dir: PathBuf::from("static"),
            steam_profile_url: None,
            recomplauncher_profile_url: None,
            steam_api_key: None,
            steam_id: String::new(),
            steam_sync_cooldown_secs: DEFAULT_STEAM_SYNC_COOLDOWN_SECS,
            steam_api_base_url: DEFAULT_STEAM_API_BASE_URL.to_string(),
            steam_store_base_url: DEFAULT_STEAM_STORE_BASE_URL.to_string(),
            recomplauncher_api_base_url: DEFAULT_RECOMPLAUNCHER_API_BASE_URL.to_string(),
            recomplauncher_username: None,
            cloudredirect_s3_endpoint: None,
            cloudredirect_s3_bucket: None,
            cloudredirect_account_id: None,
            cloudredirect_s3_access_key: None,
            cloudredirect_s3_secret_key: None,
        }
    }
}

impl ServerConfig {
    pub fn from_env() -> Self {
        let port = std::env::var("PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(5050);

        let api_key = non_empty_env("API_KEY").unwrap_or_default();
        let admin_password = non_empty_env("ADMIN_PASSWORD");
        let default_admin_username = non_empty_env("DEFAULT_ADMIN_USERNAME")
            .unwrap_or_else(|| "MohandL3G".to_string());

        let (db_path, candidate_json) = match std::env::var("DATABASE_PATH") {
            Ok(p) => {
                let raw_path = PathBuf::from(p);
                if raw_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("json"))
                    .unwrap_or(false)
                {
                    let sqlite_path = raw_path.with_extension("db");
                    let json_opt = if raw_path.exists() {
                        Some(raw_path)
                    } else {
                        None
                    };
                    (sqlite_path, json_opt)
                } else {
                    let json_candidate = raw_path.with_extension("json");
                    let json_opt = if json_candidate.exists() {
                        Some(json_candidate)
                    } else if let Some(parent) = raw_path.parent() {
                        let parent_json = if parent.as_os_str().is_empty() {
                            PathBuf::from("library_database.json")
                        } else {
                            parent.join("library_database.json")
                        };
                        if parent_json.exists() {
                            Some(parent_json)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    (raw_path, json_opt)
                }
            }
            Err(_) => {
                let default_container_data = PathBuf::from("/data");
                if default_container_data.exists() && default_container_data.is_dir() {
                    let db = default_container_data.join("trophyvault.db");
                    let json = default_container_data.join("library_database.json");
                    (db, if json.exists() { Some(json) } else { None })
                } else {
                    let db = PathBuf::from("./data/trophyvault.db");
                    let json = PathBuf::from("./data/library_database.json");
                    (db, if json.exists() { Some(json) } else { None })
                }
            }
        };

        if let Some(ref json_path) = candidate_json {
            if let Err(e) = migrate_json_to_sqlite_if_needed(json_path, &db_path) {
                tracing::warn!(
                    "Migration from JSON ({}) to SQLite ({}) failed: {}",
                    json_path.display(),
                    db_path.display(),
                    e
                );
            }
        }

        let avatar_path = match std::env::var("AVATAR_PATH") {
            Ok(p) => PathBuf::from(p),
            Err(_) => {
                let default_container_data = PathBuf::from("/data");
                if default_container_data.exists() && default_container_data.is_dir() {
                    default_container_data.join("avatar.png")
                } else if let Some(parent) = db_path.parent() {
                    if !parent.as_os_str().is_empty() {
                        parent.join("avatar.png")
                    } else {
                        PathBuf::from("./data/avatar.png")
                    }
                } else {
                    PathBuf::from("./data/avatar.png")
                }
            }
        };

        let static_dir = match std::env::var("STATIC_DIR") {
            Ok(s) => PathBuf::from(s),
            Err(_) => {
                if PathBuf::from("./static").exists() {
                    PathBuf::from("./static")
                } else if PathBuf::from("./crates/server/static").exists() {
                    PathBuf::from("./crates/server/static")
                } else {
                    PathBuf::from("static")
                }
            }
        };

        let steam_api_base_url = non_empty_env("STEAM_API_BASE_URL")
            .unwrap_or_else(|| DEFAULT_STEAM_API_BASE_URL.to_string());
        let steam_store_base_url = non_empty_env("STEAM_STORE_BASE_URL")
            .unwrap_or_else(|| DEFAULT_STEAM_STORE_BASE_URL.to_string());
        let recomplauncher_api_base_url = non_empty_env("RECOMPLAUNCHER_API_BASE_URL")
            .unwrap_or_else(|| DEFAULT_RECOMPLAUNCHER_API_BASE_URL.to_string());

        Self {
            port,
            api_key,
            admin_password,
            default_admin_username,
            username: None,
            slogan: None,
            db_path,
            avatar_path,
            static_dir,
            steam_profile_url: None,
            recomplauncher_profile_url: None,
            steam_api_key: None,
            steam_id: String::new(),
            steam_sync_cooldown_secs: DEFAULT_STEAM_SYNC_COOLDOWN_SECS,
            steam_api_base_url,
            steam_store_base_url,
            recomplauncher_api_base_url,
            recomplauncher_username: None,
            cloudredirect_s3_endpoint: None,
            cloudredirect_s3_bucket: None,
            cloudredirect_account_id: None,
            cloudredirect_s3_access_key: None,
            cloudredirect_s3_secret_key: None,
        }
    }
}

/// Active per-user runtime settings stored in SQLite `user_metadata`.
#[derive(Debug, Clone)]
pub struct RuntimeSettings {
    pub username: Option<String>,
    pub slogan: Option<String>,
    pub steam_profile_url: Option<String>,
    pub recomplauncher_profile_url: Option<String>,
    pub steam_api_key: Option<String>,
    pub steam_id: String,
    pub steam_sync_cooldown_secs: u64,
    pub steam_api_base_url: String,
    pub steam_store_base_url: String,
    pub recomplauncher_api_base_url: String,
    pub recomplauncher_username: Option<String>,
    pub cloudredirect_s3_endpoint: Option<String>,
    pub cloudredirect_s3_bucket: Option<String>,
    pub cloudredirect_account_id: Option<String>,
    pub cloudredirect_s3_access_key: Option<String>,
    pub cloudredirect_s3_secret_key: Option<String>,
}

impl RuntimeSettings {
    pub fn for_new_user(config: &ServerConfig, display_name: &str) -> Self {
        Self {
            username: Some(display_name.to_string()),
            slogan: None,
            steam_profile_url: None,
            recomplauncher_profile_url: None,
            steam_api_key: None,
            steam_id: String::new(),
            steam_sync_cooldown_secs: config.steam_sync_cooldown_secs,
            steam_api_base_url: config.steam_api_base_url.clone(),
            steam_store_base_url: config.steam_store_base_url.clone(),
            recomplauncher_api_base_url: config.recomplauncher_api_base_url.clone(),
            recomplauncher_username: None,
            cloudredirect_s3_endpoint: None,
            cloudredirect_s3_bucket: None,
            cloudredirect_account_id: None,
            cloudredirect_s3_access_key: None,
            cloudredirect_s3_secret_key: None,
        }
    }

    pub fn from_metadata(meta: &HashMap<String, String>, config: &ServerConfig, default_steam_id: &str) -> Self {
        Self {
            username: meta_non_empty(meta, meta_keys::PROFILE_USERNAME)
                .or_else(|| config.username.clone()),
            slogan: meta_non_empty(meta, meta_keys::PROFILE_SLOGAN)
                .or_else(|| config.slogan.clone()),
            steam_profile_url: meta_non_empty(meta, meta_keys::STEAM_PROFILE_URL)
                .or_else(|| config.steam_profile_url.clone()),
            recomplauncher_profile_url: meta_non_empty(meta, meta_keys::RECOMPLAUNCHER_PROFILE_URL)
                .or_else(|| config.recomplauncher_profile_url.clone()),
            steam_api_key: meta_non_empty(meta, meta_keys::STEAM_API_KEY)
                .or_else(|| config.steam_api_key.clone()),
            steam_id: meta_non_empty(meta, meta_keys::STEAM_ID)
                .unwrap_or_else(|| default_steam_id.to_string()),
            steam_sync_cooldown_secs: meta_non_empty(meta, meta_keys::STEAM_SYNC_COOLDOWN_SECS)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(config.steam_sync_cooldown_secs),
            steam_api_base_url: config.steam_api_base_url.clone(),
            steam_store_base_url: config.steam_store_base_url.clone(),
            recomplauncher_api_base_url: config.recomplauncher_api_base_url.clone(),
            recomplauncher_username: meta_non_empty(meta, meta_keys::RECOMPLAUNCHER_USERNAME)
                .or_else(|| config.recomplauncher_username.clone()),
            cloudredirect_s3_endpoint: meta_non_empty(meta, meta_keys::CLOUDREDIRECT_S3_ENDPOINT)
                .or_else(|| config.cloudredirect_s3_endpoint.clone()),
            cloudredirect_s3_bucket: meta_non_empty(meta, meta_keys::CLOUDREDIRECT_S3_BUCKET)
                .or_else(|| config.cloudredirect_s3_bucket.clone()),
            cloudredirect_account_id: meta_non_empty(meta, meta_keys::CLOUDREDIRECT_ACCOUNT_ID)
                .or_else(|| config.cloudredirect_account_id.clone()),
            cloudredirect_s3_access_key: meta_non_empty(meta, meta_keys::CLOUDREDIRECT_S3_ACCESS_KEY)
                .or_else(|| config.cloudredirect_s3_access_key.clone()),
            cloudredirect_s3_secret_key: meta_non_empty(meta, meta_keys::CLOUDREDIRECT_S3_SECRET_KEY)
                .or_else(|| config.cloudredirect_s3_secret_key.clone()),
        }
    }
}

/// Global server-wide settings managed by Admin.
#[derive(Debug, Clone)]
pub struct ServerGlobalSettings {
    pub registration_mode: String, // "open" | "invite" | "closed"
    pub default_username: String,
    pub allow_user_lan_s3: bool,
}

impl Default for ServerGlobalSettings {
    fn default() -> Self {
        Self {
            registration_mode: "closed".to_string(),
            default_username: String::new(),
            allow_user_lan_s3: false,
        }
    }
}

/// Isolated runtime vault state for one user account.
pub struct UserVault {
    pub user: UserRecord,
    pub database: LibraryDatabase,
    pub last_modified: SystemTime,
    pub settings: RuntimeSettings,
    pub last_steam_sync_at: Option<u64>,
    pub last_steam_sync_status: Option<String>,
    pub last_steam_sync_message: Option<String>,
    pub steam_persona_name: Option<String>,
    pub steam_avatar_url: Option<String>,
    pub sync_in_progress: Arc<AtomicBool>,
    pub sync_lock: Arc<tokio::sync::Mutex<()>>,
    pub last_recomplauncher_sync_at: Option<u64>,
    pub last_recomplauncher_sync_status: Option<String>,
    pub last_recomplauncher_sync_message: Option<String>,
    pub recomplauncher_sync_in_progress: Arc<AtomicBool>,
    pub recomplauncher_sync_lock: Arc<tokio::sync::Mutex<()>>,
    pub last_cloudredirect_sync_at: Option<u64>,
    pub last_cloudredirect_sync_status: Option<String>,
    pub last_cloudredirect_sync_message: Option<String>,
    pub cloudredirect_sync_in_progress: Arc<AtomicBool>,
    pub cloudredirect_sync_lock: Arc<tokio::sync::Mutex<()>>,
}

impl UserVault {
    pub fn from_db(
        conn: &rusqlite::Connection,
        user: UserRecord,
        config: &ServerConfig,
    ) -> Self {
        let database = load_user_library_database(conn, user.id, &user.display_name)
            .unwrap_or_else(|_| LibraryDatabase {
                version: 1,
                last_updated: current_timestamp(),
                preferences: DatabasePreferences {
                    username: user.display_name.clone(),
                    title_line: "Trophy Hunter".to_string(),
                    ..Default::default()
                },
                manual_games: Vec::new(),
                games: HashMap::new(),
            });
        let meta = get_all_user_metadata(conn, user.id).unwrap_or_default();
        let settings = RuntimeSettings::from_metadata(&meta, config, "");

        Self {
            last_steam_sync_at: meta
                .get(meta_keys::LAST_STEAM_SYNC_AT)
                .and_then(|v| v.parse::<u64>().ok()),
            last_steam_sync_status: meta.get(meta_keys::LAST_STEAM_SYNC_STATUS).cloned(),
            last_steam_sync_message: meta.get(meta_keys::LAST_STEAM_SYNC_MESSAGE).cloned(),
            steam_persona_name: meta.get(meta_keys::STEAM_PERSONA_NAME).cloned(),
            steam_avatar_url: meta.get(meta_keys::STEAM_AVATAR_URL).cloned(),
            sync_in_progress: Arc::new(AtomicBool::new(false)),
            sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            last_recomplauncher_sync_at: meta
                .get(meta_keys::LAST_RECOMPLAUNCHER_SYNC_AT)
                .and_then(|v| v.parse::<u64>().ok()),
            last_recomplauncher_sync_status: meta
                .get(meta_keys::LAST_RECOMPLAUNCHER_SYNC_STATUS)
                .cloned(),
            last_recomplauncher_sync_message: meta
                .get(meta_keys::LAST_RECOMPLAUNCHER_SYNC_MESSAGE)
                .cloned(),
            recomplauncher_sync_in_progress: Arc::new(AtomicBool::new(false)),
            recomplauncher_sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            last_cloudredirect_sync_at: meta
                .get(meta_keys::LAST_CLOUDREDIRECT_SYNC_AT)
                .and_then(|v| v.parse::<u64>().ok()),
            last_cloudredirect_sync_status: meta
                .get(meta_keys::LAST_CLOUDREDIRECT_SYNC_STATUS)
                .cloned(),
            last_cloudredirect_sync_message: meta
                .get(meta_keys::LAST_CLOUDREDIRECT_SYNC_MESSAGE)
                .cloned(),
            cloudredirect_sync_in_progress: Arc::new(AtomicBool::new(false)),
            cloudredirect_sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            user,
            database,
            last_modified: SystemTime::now(),
            settings,
        }
    }

    pub fn new_empty(user: UserRecord, config: &ServerConfig, database: LibraryDatabase) -> Self {
        let mut settings = RuntimeSettings::for_new_user(config, &user.display_name);
        if !config.steam_id.is_empty() {
            settings.steam_id = config.steam_id.clone();
        }
        Self {
            last_steam_sync_at: None,
            last_steam_sync_status: None,
            last_steam_sync_message: None,
            steam_persona_name: None,
            steam_avatar_url: None,
            sync_in_progress: Arc::new(AtomicBool::new(false)),
            sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            last_recomplauncher_sync_at: None,
            last_recomplauncher_sync_status: None,
            last_recomplauncher_sync_message: None,
            recomplauncher_sync_in_progress: Arc::new(AtomicBool::new(false)),
            recomplauncher_sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            last_cloudredirect_sync_at: None,
            last_cloudredirect_sync_status: None,
            last_cloudredirect_sync_message: None,
            cloudredirect_sync_in_progress: Arc::new(AtomicBool::new(false)),
            cloudredirect_sync_lock: Arc::new(tokio::sync::Mutex::new(())),
            user,
            database,
            last_modified: SystemTime::now(),
            settings,
        }
    }

    pub fn effective_username(&self) -> String {
        if let Some(ref uname) = self.settings.username {
            let trimmed = uname.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        if !self.user.display_name.trim().is_empty() {
            return self.user.display_name.clone();
        }
        self.user.username.clone()
    }

    pub fn effective_slogan(&self) -> String {
        self.settings
            .slogan
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    }

    pub fn effective_steam_profile_url(&self) -> String {
        self.settings
            .steam_profile_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                let sid = self.settings.steam_id.trim();
                if sid.is_empty() {
                    String::new()
                } else {
                    format!("https://steamcommunity.com/profiles/{}", sid)
                }
            })
    }

    pub fn effective_recomplauncher_profile_url(&self) -> String {
        self.settings
            .recomplauncher_profile_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                let uname = self
                    .settings
                    .recomplauncher_username
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                if uname.is_empty() {
                    String::new()
                } else {
                    format!("https://recomplauncher.com/achievements/u/{}", uname)
                }
            })
    }

    fn cooldown_for(&self, last_sync_at: Option<u64>, now: u64) -> u64 {
        match last_sync_at {
            Some(last) => {
                let elapsed = now.saturating_sub(last);
                self.settings.steam_sync_cooldown_secs.saturating_sub(elapsed)
            }
            None => 0,
        }
    }

    pub fn cooldown_remaining_secs(&self, now: u64) -> u64 {
        self.cooldown_for(self.last_steam_sync_at, now)
    }

    pub fn is_recomplauncher_configured(&self) -> bool {
        self.settings
            .recomplauncher_username
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn recomplauncher_cooldown_remaining_secs(&self, now: u64) -> u64 {
        self.cooldown_for(self.last_recomplauncher_sync_at, now)
    }

    pub fn is_cloudredirect_configured(&self) -> bool {
        [
            self.settings.cloudredirect_s3_endpoint.as_deref(),
            self.settings.cloudredirect_s3_bucket.as_deref(),
            self.settings.cloudredirect_account_id.as_deref(),
            self.settings.cloudredirect_s3_access_key.as_deref(),
            self.settings.cloudredirect_s3_secret_key.as_deref(),
        ]
        .into_iter()
        .all(|opt| opt.map(|s| !s.trim().is_empty()).unwrap_or(false))
    }

    pub fn cloudredirect_cooldown_remaining_secs(&self, now: u64) -> u64 {
        self.cooldown_for(self.last_cloudredirect_sync_at, now)
    }

    pub fn persist_settings_to_conn(
        &self,
        conn_arc: &Arc<Mutex<rusqlite::Connection>>,
    ) -> Result<(), std::io::Error> {
        let mut conn = conn_arc
            .lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let cooldown_str = self.settings.steam_sync_cooldown_secs.to_string();
        let steam_id_opt = if self.settings.steam_id.trim().is_empty() {
            None
        } else {
            Some(self.settings.steam_id.as_str())
        };
        apply_user_metadata_batch(
            &mut conn,
            self.user.id,
            &[
                (meta_keys::PROFILE_USERNAME, self.settings.username.as_deref()),
                (meta_keys::PROFILE_SLOGAN, self.settings.slogan.as_deref()),
                (
                    meta_keys::STEAM_PROFILE_URL,
                    self.settings.steam_profile_url.as_deref(),
                ),
                (
                    meta_keys::RECOMPLAUNCHER_PROFILE_URL,
                    self.settings.recomplauncher_profile_url.as_deref(),
                ),
                (meta_keys::STEAM_API_KEY, self.settings.steam_api_key.as_deref()),
                (meta_keys::STEAM_ID, steam_id_opt),
                (meta_keys::STEAM_SYNC_COOLDOWN_SECS, Some(cooldown_str.as_str())),
                (
                    meta_keys::RECOMPLAUNCHER_USERNAME,
                    self.settings.recomplauncher_username.as_deref(),
                ),
                (
                    meta_keys::CLOUDREDIRECT_S3_ENDPOINT,
                    self.settings.cloudredirect_s3_endpoint.as_deref(),
                ),
                (
                    meta_keys::CLOUDREDIRECT_S3_BUCKET,
                    self.settings.cloudredirect_s3_bucket.as_deref(),
                ),
                (
                    meta_keys::CLOUDREDIRECT_ACCOUNT_ID,
                    self.settings.cloudredirect_account_id.as_deref(),
                ),
                (
                    meta_keys::CLOUDREDIRECT_S3_ACCESS_KEY,
                    self.settings.cloudredirect_s3_access_key.as_deref(),
                ),
                (
                    meta_keys::CLOUDREDIRECT_S3_SECRET_KEY,
                    self.settings.cloudredirect_s3_secret_key.as_deref(),
                ),
                (meta_keys::LEGACY_RECOMPVAULT_API_URL, None),
                (meta_keys::LEGACY_RECOMPVAULT_API_KEY, None),
                (meta_keys::LEGACY_CLOUDREDIRECT_API_URL, None),
                (meta_keys::LEGACY_CLOUDREDIRECT_API_KEY, None),
            ],
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }

    pub fn persist_recomplauncher_sync_metadata(
        &self,
        conn_arc: &Arc<Mutex<rusqlite::Connection>>,
    ) -> Result<(), std::io::Error> {
        let mut conn = conn_arc
            .lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let sync_at_str = self.last_recomplauncher_sync_at.map(|v| v.to_string());
        apply_user_metadata_batch(
            &mut conn,
            self.user.id,
            &[
                (meta_keys::LAST_RECOMPLAUNCHER_SYNC_AT, sync_at_str.as_deref()),
                (
                    meta_keys::LAST_RECOMPLAUNCHER_SYNC_STATUS,
                    self.last_recomplauncher_sync_status.as_deref(),
                ),
                (
                    meta_keys::LAST_RECOMPLAUNCHER_SYNC_MESSAGE,
                    self.last_recomplauncher_sync_message.as_deref(),
                ),
            ],
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }

    pub fn persist_cloudredirect_sync_metadata(
        &self,
        conn_arc: &Arc<Mutex<rusqlite::Connection>>,
    ) -> Result<(), std::io::Error> {
        let mut conn = conn_arc
            .lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let sync_at_str = self.last_cloudredirect_sync_at.map(|v| v.to_string());
        apply_user_metadata_batch(
            &mut conn,
            self.user.id,
            &[
                (meta_keys::LAST_CLOUDREDIRECT_SYNC_AT, sync_at_str.as_deref()),
                (
                    meta_keys::LAST_CLOUDREDIRECT_SYNC_STATUS,
                    self.last_cloudredirect_sync_status.as_deref(),
                ),
                (
                    meta_keys::LAST_CLOUDREDIRECT_SYNC_MESSAGE,
                    self.last_cloudredirect_sync_message.as_deref(),
                ),
            ],
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }

    pub fn persist_sync_metadata(
        &self,
        conn_arc: &Arc<Mutex<rusqlite::Connection>>,
    ) -> Result<(), std::io::Error> {
        let mut conn = conn_arc
            .lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        let sync_at_str = self.last_steam_sync_at.map(|v| v.to_string());
        apply_user_metadata_batch(
            &mut conn,
            self.user.id,
            &[
                (meta_keys::LAST_STEAM_SYNC_AT, sync_at_str.as_deref()),
                (
                    meta_keys::LAST_STEAM_SYNC_STATUS,
                    self.last_steam_sync_status.as_deref(),
                ),
                (
                    meta_keys::LAST_STEAM_SYNC_MESSAGE,
                    self.last_steam_sync_message.as_deref(),
                ),
                (
                    meta_keys::STEAM_PERSONA_NAME,
                    self.steam_persona_name.as_deref(),
                ),
                (
                    meta_keys::STEAM_AVATAR_URL,
                    self.steam_avatar_url.as_deref(),
                ),
            ],
        )
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }
}

pub struct AppState {
    pub vaults: HashMap<i64, UserVault>,
    pub username_to_id: HashMap<String, i64>,
    pub server_settings: ServerGlobalSettings,
    pub db_path: PathBuf,
    pub avatar_dir: PathBuf,
    pub legacy_avatar_path: PathBuf,
    pub config: ServerConfig,
    pub update_tx: tokio::sync::broadcast::Sender<i64>,
    pub conn: Arc<Mutex<rusqlite::Connection>>,
    pub auth_rate_limiter: Arc<crate::security::AuthRateLimiter>,
}

pub type SharedState = Arc<RwLock<AppState>>;

fn meta_non_empty(meta: &HashMap<String, String>, key: &str) -> Option<String> {
    meta.get(key)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl AppState {
    pub fn new(config: &ServerConfig) -> Self {
        let db_path = resolve_sqlite_path(&config.db_path);
        if let Some(json_path) = find_migration_json_candidate(&config.db_path, &db_path) {
            if let Err(e) = migrate_json_to_sqlite_if_needed(&json_path, &db_path) {
                tracing::warn!(
                    "Migration from JSON ({}) to SQLite ({}) failed: {}",
                    json_path.display(),
                    db_path.display(),
                    e
                );
            }
        }

        let mut conn = open_or_create_db(&db_path).unwrap_or_else(|e| {
            panic!(
                "Failed to open or create SQLite DB at {}: {}",
                db_path.display(),
                e
            )
        });
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for suffix in ["", "-wal", "-shm"] {
                let p = if suffix.is_empty() {
                    db_path.clone()
                } else {
                    PathBuf::from(format!("{}{}", db_path.display(), suffix))
                };
                if p.exists() {
                    let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
                }
            }
        }

        let avatar_dir = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join("avatars"))
            .unwrap_or_else(|| PathBuf::from("./data/avatars"));

        let user_count = count_users(&conn).unwrap_or(0);
        if user_count == 0 && has_legacy_single_user_data(&conn).unwrap_or(false) {
            let legacy_meta = get_all_metadata(&conn).unwrap_or_default();
            let admin_username = config.default_admin_username.trim();
            let admin_username = if admin_username.is_empty() {
                "MohandL3G"
            } else {
                admin_username
            };
            let display_name = meta_non_empty(&legacy_meta, meta_keys::PROFILE_USERNAME)
                .unwrap_or_else(|| admin_username.to_string());

            let admin_pw = config.admin_password.as_deref().unwrap_or_else(|| {
                panic!(
                    "FATAL: Existing single-user TrophyVault database found, so ADMIN_PASSWORD env var is required once to seed the '{}' admin account.",
                    admin_username
                )
            });
            let pw_hash = crate::security::hash_password(admin_pw)
                .expect("Failed to hash initial admin password");
            let api_key_hash = if !config.api_key.trim().is_empty() {
                Some(crate::security::hash_token_sha256(config.api_key.trim()))
            } else {
                None
            };
            let avatar_filename = if config.avatar_path.exists() {
                let _ = std::fs::create_dir_all(&avatar_dir);
                let target = avatar_dir.join("1.png");
                if std::fs::copy(&config.avatar_path, &target).is_ok() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600));
                    }
                    Some("1.png".to_string())
                } else {
                    None
                }
            } else {
                None
            };

            match migrate_legacy_data_to_admin(
                &mut conn,
                admin_username,
                &display_name,
                &pw_hash,
                api_key_hash.as_deref(),
                avatar_filename.as_deref(),
                current_timestamp(),
            ) {
                Ok(Some(admin)) => {
                    tracing::info!(
                        "Migrated legacy single-user database into Admin account '{}' (id={})",
                        admin.username,
                        admin.id
                    );
                }
                Ok(None) => {}
                Err(e) => {
                    panic!("Failed to migrate legacy database to multi-user schema: {}", e);
                }
            }
        }

        let ss_map = get_all_server_settings(&conn).unwrap_or_default();
        let registration_mode = ss_map
            .get(server_setting_keys::REGISTRATION_MODE)
            .cloned()
            .unwrap_or_else(|| "closed".to_string());
        let allow_user_lan_s3 = ss_map
            .get(server_setting_keys::ALLOW_USER_LAN_S3)
            .map(|v| v == "true")
            .unwrap_or(false);
        let default_username = ss_map
            .get(server_setting_keys::DEFAULT_USERNAME)
            .cloned()
            .unwrap_or_default();

        let users = list_users(&conn).unwrap_or_default();
        let mut vaults = HashMap::new();
        let mut username_to_id = HashMap::new();
        for user in users {
            username_to_id.insert(user.username.to_ascii_lowercase(), user.id);
            let vault = UserVault::from_db(&conn, user, config);
            vaults.insert(vault.user.id, vault);
        }

        let resolved_default = if !default_username.is_empty()
            && username_to_id.contains_key(&default_username.to_ascii_lowercase())
        {
            default_username
        } else {
            vaults
                .values()
                .find(|v| v.user.role == "admin")
                .or_else(|| vaults.values().next())
                .map(|v| v.user.username.clone())
                .unwrap_or_default()
        };

        let (update_tx, _) = tokio::sync::broadcast::channel(100);

        Self {
            vaults,
            username_to_id,
            server_settings: ServerGlobalSettings {
                registration_mode,
                default_username: resolved_default,
                allow_user_lan_s3,
            },
            db_path,
            avatar_dir,
            legacy_avatar_path: config.avatar_path.clone(),
            config: config.clone(),
            update_tx,
            conn: Arc::new(Mutex::new(conn)),
            auth_rate_limiter: Arc::new(crate::security::AuthRateLimiter::new()),
        }
    }

    /// Creates an initialized state seeded with one Admin user for unit/integration tests.
    pub fn with_database(config: &ServerConfig, database: LibraryDatabase) -> Self {
        let db_path = resolve_sqlite_path(&config.db_path);
        let mut conn = open_or_create_db(&db_path).unwrap_or_else(|e| {
            panic!(
                "Failed to open or create SQLite DB at {}: {}",
                db_path.display(),
                e
            )
        });
        let admin_pw = config
            .admin_password
            .as_deref()
            .unwrap_or("admin-pass-change-me");
        let pw_hash =
            crate::security::hash_password(admin_pw).expect("hash test admin password");
        let api_key_hash = if !config.api_key.trim().is_empty() {
            Some(crate::security::hash_token_sha256(config.api_key.trim()))
        } else {
            None
        };
        let uname = config.default_admin_username.clone();
        let display = if !database.preferences.username.trim().is_empty() {
            database.preferences.username.clone()
        } else {
            uname.clone()
        };
        let user = trophyvault_core::db::create_user(
            &conn,
            &uname,
            &display,
            "admin",
            &pw_hash,
            api_key_hash.as_deref(),
            current_timestamp(),
        )
        .expect("create seeded admin user");
        save_user_library_database(&mut conn, user.id, &database).expect("save seeded library");
        let _ = set_server_setting(&conn, server_setting_keys::DEFAULT_USERNAME, &uname);
        let _ = set_server_setting(&conn, server_setting_keys::REGISTRATION_MODE, "closed");
        let _ = set_server_setting(&conn, server_setting_keys::ALLOW_USER_LAN_S3, "false");

        let mut vault = UserVault::new_empty(user.clone(), config, database);
        if let Err(e) = save_user_library_database(&mut conn, user.id, &vault.database) {
            tracing::warn!("Failed saving test user db: {}", e);
        }
        // Apply any config overrides (e.g. from test ServerConfig) cleanly
        vault.settings.steam_api_key = config.steam_api_key.clone();
        if !config.steam_id.is_empty() {
            vault.settings.steam_id = config.steam_id.clone();
        }
        vault.settings.recomplauncher_username = config.recomplauncher_username.clone();
        vault.settings.cloudredirect_s3_endpoint = config.cloudredirect_s3_endpoint.clone();
        vault.settings.cloudredirect_s3_bucket = config.cloudredirect_s3_bucket.clone();
        vault.settings.cloudredirect_account_id = config.cloudredirect_account_id.clone();
        vault.settings.cloudredirect_s3_access_key = config.cloudredirect_s3_access_key.clone();
        vault.settings.cloudredirect_s3_secret_key = config.cloudredirect_s3_secret_key.clone();

        let avatar_dir = db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join("avatars"))
            .unwrap_or_else(|| PathBuf::from("./data/avatars"));

        let mut vaults = HashMap::new();
        vaults.insert(user.id, vault);
        let mut username_to_id = HashMap::new();
        username_to_id.insert(uname.to_ascii_lowercase(), user.id);

        let (update_tx, _) = tokio::sync::broadcast::channel(100);

        Self {
            vaults,
            username_to_id,
            server_settings: ServerGlobalSettings {
                registration_mode: "closed".to_string(),
                default_username: uname,
                allow_user_lan_s3: false,
            },
            db_path,
            avatar_dir,
            legacy_avatar_path: config.avatar_path.clone(),
            config: config.clone(),
            update_tx,
            conn: Arc::new(Mutex::new(conn)),
            auth_rate_limiter: Arc::new(crate::security::AuthRateLimiter::new()),
        }
    }

    /// Returns true if no user accounts exist yet (First-Time Admin Setup required).
    pub fn setup_required(&self) -> bool {
        self.vaults.is_empty()
    }

    /// Resolves a username (case-insensitive) to its numeric `user_id`.
    pub fn find_user_id_by_username(&self, username: &str) -> Option<i64> {
        let key = username.trim().to_ascii_lowercase();
        if key.is_empty() {
            return None;
        }
        self.username_to_id.get(&key).copied()
    }

    /// Resolves the target public user ID from an optional requested username,
    /// falling back to `server_settings.default_username` or the first admin when `None`.
    pub fn resolve_public_user_id(&self, requested: Option<&str>) -> Option<i64> {
        if let Some(req) = requested.map(str::trim).filter(|s| !s.is_empty()) {
            return self
                .find_user_id_by_username(req)
                .filter(|id| self.vaults.get(id).map(|v| !v.user.disabled).unwrap_or(false));
        }
        if !self.server_settings.default_username.is_empty() {
            if let Some(id) = self.find_user_id_by_username(&self.server_settings.default_username) {
                if self.vaults.get(&id).map(|v| !v.user.disabled).unwrap_or(false) {
                    return Some(id);
                }
            }
        }
        self.vaults
            .values()
            .filter(|v| !v.user.disabled)
            .min_by_key(|v| (if v.user.role == "admin" { 0 } else { 1 }, v.user.id))
            .map(|v| v.user.id)
    }

    pub fn vault(&self, user_id: i64) -> Option<&UserVault> {
        self.vaults.get(&user_id)
    }

    pub fn vault_mut(&mut self, user_id: i64) -> Option<&mut UserVault> {
        self.vaults.get_mut(&user_id)
    }

    /// Resolves an authenticated user strictly from the HTTP-only session cookie.
    pub fn authenticate_session(&self, headers: &axum::http::HeaderMap) -> Option<UserRecord> {
        let conn = self.conn.lock().ok()?;
        let now = current_timestamp();
        let raw_token =
            crate::security::extract_cookie_value(headers, crate::security::SESSION_COOKIE_NAME)?;
        let token_hash = crate::security::hash_token_sha256(&raw_token);
        let user = trophyvault_core::db::get_session_user(&conn, &token_hash, now).ok()??;
        if self.vaults.contains_key(&user.id) {
            Some(user)
        } else {
            None
        }
    }

    /// Resolves an authenticated user from Session Cookie first, then Bearer personal API key.
    pub fn authenticate_request(&self, headers: &axum::http::HeaderMap) -> Option<UserRecord> {
        if let Some(user) = self.authenticate_session(headers) {
            return Some(user);
        }

        let conn = self.conn.lock().ok()?;
        if let Some(auth_header) = headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
        {
            if let Some(rest) = auth_header.strip_prefix("Bearer ") {
                let token = rest.trim();
                if !token.is_empty() {
                    let key_hash = crate::security::hash_token_sha256(token);
                    if let Ok(Some(user)) =
                        trophyvault_core::db::get_user_by_api_key_hash(&conn, &key_hash)
                    {
                        if self.vaults.contains_key(&user.id) {
                            return Some(user);
                        }
                    }
                }
            }
        }

        None
    }

    /// Returns whether the user is allowed to use RFC 1918 LAN / loopback S3 endpoints.
    pub fn user_allows_lan_s3(&self, user_id: i64) -> bool {
        if let Some(v) = self.vaults.get(&user_id) {
            return v.user.role == "admin" || self.server_settings.allow_user_lan_s3;
        }
        false
    }

    /// Registers an initialized `UserVault` into in-memory state.
    pub fn insert_vault(&mut self, vault: UserVault) {
        let id = vault.user.id;
        let uname_key = vault.user.username.to_ascii_lowercase();
        self.username_to_id.insert(uname_key, id);
        self.vaults.insert(id, vault);
    }

    /// Removes a user vault from in-memory state and deletes their avatar file on disk.
    pub fn remove_vault(&mut self, user_id: i64) {
        if let Some(v) = self.vaults.remove(&user_id) {
            self.username_to_id.remove(&v.user.username.to_ascii_lowercase());
            if let Some(fname) = v.user.avatar_filename {
                let p = self.avatar_dir.join(fname);
                let _ = std::fs::remove_file(p);
            }
        }
    }

    /// Resolves avatar path on disk for a specific user (falling back to legacy path if matching).
    pub fn user_avatar_path(&self, user_id: i64) -> Option<PathBuf> {
        let v = self.vaults.get(&user_id)?;
        if let Some(ref fname) = v.user.avatar_filename {
            let candidate = self.avatar_dir.join(fname);
            if candidate.exists() {
                return Some(candidate);
            }
        }
        None
    }

    /// Broadcasts an update notification tagged with the affected `user_id`.
    pub fn broadcast_update(&self, user_id: i64) {
        let _ = self.update_tx.send(user_id);
    }

    /// Atomically persists a user's `LibraryDatabase` snapshot to SQLite.
    pub fn save_user_db_atomic(
        &self,
        user_id: i64,
        db: &LibraryDatabase,
    ) -> Result<(), std::io::Error> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        save_user_library_database(&mut conn, user_id, db)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        Ok(())
    }

    /// Purges all games for a specific user inside SQLite.
    pub fn purge_user_db(&self, user_id: i64) -> Result<(), std::io::Error> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        purge_user_library_database(&mut conn, user_id)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        Ok(())
    }
}

/// Kept for any helper that calls `load_library_database_from_sqlite` directly in tests.
pub fn _touch_legacy_compat(conn: &rusqlite::Connection) -> bool {
    load_library_database_from_sqlite(conn).is_ok()
}
