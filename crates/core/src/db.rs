//! SQLite persistent storage engine and migration subsystem for TrophyVault.
//!
//! Provides schema creation, atomic transactions, serialization of `LibraryDatabase`
//! to/from SQLite tables (`games`, `trophies`, `preferences`, `manual_games`),
//! and seamless migration from existing `library_database.json` files.

use crate::storage::{
    DatabasePreferences, LibraryDatabase, ManualGameSetting, SavedGameEntry, SavedTrophy,
};
use rusqlite::{params, Connection, OptionalExtension, Result as SqliteResult};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// Error type for database and migration operations.
#[derive(Debug)]
pub enum DbError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    Json(serde_json::Error),
    Migration(String),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Sqlite(e) => write!(f, "SQLite error: {}", e),
            DbError::Io(e) => write!(f, "IO error: {}", e),
            DbError::Json(e) => write!(f, "JSON error: {}", e),
            DbError::Migration(s) => write!(f, "Migration error: {}", s),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DbError::Sqlite(e) => Some(e),
            DbError::Io(e) => Some(e),
            DbError::Json(e) => Some(e),
            DbError::Migration(_) => None,
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        DbError::Sqlite(e)
    }
}

impl From<std::io::Error> for DbError {
    fn from(e: std::io::Error) -> Self {
        DbError::Io(e)
    }
}

impl From<serde_json::Error> for DbError {
    fn from(e: serde_json::Error) -> Self {
        DbError::Json(e)
    }
}

/// Initializes all required tables and indexes in the SQLite database.
pub fn init_db_schema(conn: &Connection) -> SqliteResult<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS games (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            platform TEXT NOT NULL,
            appid TEXT,
            unlocked INTEGER NOT NULL DEFAULT 0,
            total INTEGER NOT NULL DEFAULT 0,
            pct INTEGER NOT NULL DEFAULT 0,
            platinum INTEGER NOT NULL DEFAULT 0,
            base_playtime_minutes INTEGER NOT NULL DEFAULT 0,
            playtime_minutes INTEGER NOT NULL DEFAULT 0,
            last_played INTEGER,
            source TEXT NOT NULL DEFAULT '',
            last_scanned INTEGER NOT NULL DEFAULT 0,
            cover_url TEXT
        );

        CREATE TABLE IF NOT EXISTS trophies (
            game_id TEXT NOT NULL,
            id TEXT NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            grade TEXT NOT NULL DEFAULT '',
            unlocked INTEGER NOT NULL DEFAULT 0,
            unlocked_time INTEGER,
            PRIMARY KEY (game_id, id)
        );

        CREATE TABLE IF NOT EXISTS preferences (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS manual_games (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL DEFAULT '',
            platform TEXT NOT NULL DEFAULT '',
            parser_type TEXT NOT NULL DEFAULT '',
            user_dir TEXT NOT NULL DEFAULT '',
            non_steam_appid TEXT,
            enabled INTEGER NOT NULL DEFAULT 1
        );

        CREATE TABLE IF NOT EXISTS metadata (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_trophies_game_id ON trophies(game_id);

        -- Multi-user account & session tables
        CREATE TABLE IF NOT EXISTS users (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            username TEXT NOT NULL UNIQUE COLLATE NOCASE,
            display_name TEXT NOT NULL,
            role TEXT NOT NULL DEFAULT 'user',
            password_hash TEXT NOT NULL,
            api_key_hash TEXT,
            avatar_filename TEXT,
            disabled INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sessions (
            token_hash TEXT PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            last_seen_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS invite_codes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            code_hash TEXT NOT NULL UNIQUE,
            code_prefix TEXT NOT NULL DEFAULT '',
            label TEXT NOT NULL DEFAULT '',
            created_by INTEGER REFERENCES users(id) ON DELETE SET NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER,
            max_uses INTEGER NOT NULL DEFAULT 1,
            uses_count INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS server_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS user_games (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            id TEXT NOT NULL,
            name TEXT NOT NULL,
            platform TEXT NOT NULL,
            appid TEXT,
            unlocked INTEGER NOT NULL DEFAULT 0,
            total INTEGER NOT NULL DEFAULT 0,
            pct INTEGER NOT NULL DEFAULT 0,
            platinum INTEGER NOT NULL DEFAULT 0,
            base_playtime_minutes INTEGER NOT NULL DEFAULT 0,
            playtime_minutes INTEGER NOT NULL DEFAULT 0,
            last_played INTEGER,
            source TEXT NOT NULL DEFAULT '',
            last_scanned INTEGER NOT NULL DEFAULT 0,
            cover_url TEXT,
            PRIMARY KEY (user_id, id)
        );

        CREATE TABLE IF NOT EXISTS user_trophies (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            game_id TEXT NOT NULL,
            id TEXT NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            description TEXT NOT NULL DEFAULT '',
            grade TEXT NOT NULL DEFAULT '',
            unlocked INTEGER NOT NULL DEFAULT 0,
            unlocked_time INTEGER,
            PRIMARY KEY (user_id, game_id, id)
        );

        CREATE TABLE IF NOT EXISTS user_preferences (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY (user_id, key)
        );

        CREATE TABLE IF NOT EXISTS user_manual_games (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            id TEXT NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            platform TEXT NOT NULL DEFAULT '',
            parser_type TEXT NOT NULL DEFAULT '',
            user_dir TEXT NOT NULL DEFAULT '',
            non_steam_appid TEXT,
            enabled INTEGER NOT NULL DEFAULT 1,
            PRIMARY KEY (user_id, id)
        );

        CREATE TABLE IF NOT EXISTS user_metadata (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            PRIMARY KEY (user_id, key)
        );

        CREATE INDEX IF NOT EXISTS idx_user_trophies_game ON user_trophies(user_id, game_id);
        CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);
        CREATE INDEX IF NOT EXISTS idx_sessions_expires ON sessions(expires_at);
        CREATE INDEX IF NOT EXISTS idx_users_api_key_hash ON users(api_key_hash);
        ",
    )?;

    // Backward-compatibility schema upgrades for existing SQLite databases
    let _ = conn.execute("ALTER TABLE games ADD COLUMN base_playtime_minutes INTEGER NOT NULL DEFAULT 0;", []);
    let _ = conn.execute("ALTER TABLE games ADD COLUMN cover_url TEXT;", []);
    let _ = conn.execute("ALTER TABLE trophies ADD COLUMN unlocked INTEGER NOT NULL DEFAULT 0;", []);

    Ok(())
}

/// Opens or creates the SQLite database at `path`, enabling WAL mode and setting up the schema.
pub fn open_or_create_db(path: &Path) -> Result<Connection, rusqlite::Error> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }

    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
    )?;
    init_db_schema(&conn)?;
    Ok(conn)
}

/// Creates an in-memory SQLite database initialized with schema (useful for testing).
pub fn open_in_memory_db() -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open_in_memory()?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    init_db_schema(&conn)?;
    Ok(conn)
}

/// Checks if the SQLite database is currently empty (0 games and 0 preferences).
pub fn is_db_empty(conn: &Connection) -> Result<bool, rusqlite::Error> {
    let game_count: i64 = conn.query_row("SELECT COUNT(*) FROM games", [], |r| r.get(0))?;
    let pref_count: i64 = conn.query_row("SELECT COUNT(*) FROM preferences", [], |r| r.get(0))?;
    Ok(game_count == 0 && pref_count == 0)
}

/// Returns the total number of games currently stored in the SQLite database.
pub fn get_game_count(conn: &Connection) -> Result<usize, rusqlite::Error> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM games", [], |r| r.get(0))?;
    Ok(count as usize)
}

/// Purges all games, trophies, and manual game entries from SQLite tables within a transaction.
pub fn purge_sqlite_database(conn: &mut Connection) -> Result<(), rusqlite::Error> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM trophies;", [])?;
    tx.execute("DELETE FROM games;", [])?;
    tx.execute("DELETE FROM manual_games;", [])?;
    tx.commit()?;
    Ok(())
}

/// Reads a single key from the `metadata` table.
pub fn get_metadata(conn: &Connection, key: &str) -> SqliteResult<Option<String>> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT value FROM metadata WHERE key = ?1;",
        params![key],
        |row| row.get(0),
    )
    .optional()
}

/// Inserts or updates a key-value pair in the `metadata` table.
pub fn set_metadata(conn: &Connection, key: &str, value: &str) -> SqliteResult<()> {
    conn.execute(
        "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2);",
        params![key, value],
    )?;
    Ok(())
}

/// Deletes a key from the `metadata` table.
pub fn delete_metadata(conn: &Connection, key: &str) -> SqliteResult<()> {
    conn.execute("DELETE FROM metadata WHERE key = ?1;", params![key])?;
    Ok(())
}

/// Reads all key-value pairs from the `metadata` table.
pub fn get_all_metadata(conn: &Connection) -> SqliteResult<HashMap<String, String>> {
    let mut stmt = conn.prepare("SELECT key, value FROM metadata;")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut map = HashMap::new();
    for r in rows {
        let (k, v) = r?;
        map.insert(k, v);
    }
    Ok(map)
}

/// Atomically applies a batch of metadata upserts (`Some(val)`) and deletions (`None`).
pub fn apply_metadata_batch(
    conn: &mut Connection,
    entries: &[(&str, Option<&str>)],
) -> SqliteResult<()> {
    let tx = conn.transaction()?;
    for (key, val_opt) in entries {
        match val_opt {
            Some(val) => {
                tx.execute(
                    "INSERT OR REPLACE INTO metadata (key, value) VALUES (?1, ?2);",
                    params![key, val],
                )?;
            }
            None => {
                tx.execute("DELETE FROM metadata WHERE key = ?1;", params![key])?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Saves the entire `LibraryDatabase` snapshot into SQLite tables atomically inside a transaction.
pub fn save_library_database_to_sqlite(
    conn: &mut Connection,
    db: &LibraryDatabase,
) -> Result<(), rusqlite::Error> {
    let tx = conn.transaction()?;

    // 1. Preferences
    tx.execute("DELETE FROM preferences;", [])?;
    {
        let mut pref_stmt =
            tx.prepare("INSERT OR REPLACE INTO preferences (key, value) VALUES (?1, ?2);")?;

        let sync_settings_str = db
            .preferences
            .sync_settings
            .as_ref()
            .and_then(|s| serde_json::to_string(s).ok());

        let prefs_to_save: [(&str, Option<String>); 10] = [
            ("version", Some(db.version.to_string())),
            ("last_updated", Some(db.last_updated.to_string())),
            ("username", Some(db.preferences.username.clone())),
            ("title_line", Some(db.preferences.title_line.clone())),
            ("theme", Some(db.preferences.theme.clone())),
            ("steam_path", db.preferences.steam_path.clone()),
            ("steam_id", db.preferences.steam_id.clone()),
            ("export_path", db.preferences.export_path.clone()),
            ("auto_sync", Some(db.preferences.auto_sync.to_string())),
            ("sync_settings", sync_settings_str),
        ];

        for (key, val_opt) in &prefs_to_save {
            if let Some(val) = val_opt {
                pref_stmt.execute(params![key, val])?;
            }
        }
    }

    // 2. Manual games
    tx.execute("DELETE FROM manual_games;", [])?;
    {
        let mut manual_stmt = tx.prepare(
            "INSERT OR REPLACE INTO manual_games (id, name, platform, parser_type, user_dir, non_steam_appid, enabled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7);"
        )?;

        for m in &db.manual_games {
            manual_stmt.execute(params![
                m.id,
                m.name,
                m.platform,
                m.parser_type,
                m.user_dir,
                m.non_steam_appid,
                if m.enabled { 1i64 } else { 0i64 },
            ])?;
        }
    }

    // 3. Games & Trophies
    tx.execute("DELETE FROM trophies;", [])?;
    tx.execute("DELETE FROM games;", [])?;
    {
        let mut game_stmt = tx.prepare(
            "INSERT OR REPLACE INTO games (id, name, platform, appid, unlocked, total, pct, platinum, playtime_minutes, last_played, source, last_scanned, base_playtime_minutes, cover_url)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14);"
        )?;

        let mut trophy_stmt = tx.prepare(
            "INSERT OR REPLACE INTO trophies (game_id, id, name, description, grade, unlocked, unlocked_time)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7);"
        )?;

        for game in db.games.values() {
            game_stmt.execute(params![
                game.id,
                game.name,
                game.platform,
                game.appid,
                game.unlocked as i64,
                game.total as i64,
                game.pct as i64,
                if game.platinum { 1i64 } else { 0i64 },
                game.playtime_minutes as i64,
                game.last_played.map(|v| v as i64),
                game.source,
                game.last_scanned as i64,
                game.base_playtime_minutes as i64,
                game.cover_url,
            ])?;

            for trophy in &game.trophies {
                trophy_stmt.execute(params![
                    game.id,
                    trophy.id,
                    trophy.name,
                    trophy.description,
                    trophy.grade,
                    if trophy.unlocked { 1i64 } else { 0i64 },
                    trophy.unlocked_time,
                ])?;
            }
        }
    }

    tx.commit()?;
    Ok(())
}

/// Loads the entire `LibraryDatabase` from SQLite tables.
pub fn load_library_database_from_sqlite(
    conn: &Connection,
) -> Result<LibraryDatabase, rusqlite::Error> {
    // 1. Load preferences
    let mut pref_map = HashMap::new();
    {
        let mut pref_stmt = conn.prepare("SELECT key, value FROM preferences;")?;
        let rows = pref_stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for r in rows {
            let (k, v) = r?;
            pref_map.insert(k, v);
        }
    }

    let version = pref_map
        .get("version")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1);
    let last_updated = pref_map
        .get("last_updated")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let username = pref_map
        .get("username")
        .cloned()
        .unwrap_or_else(|| "MOHANDL3G".to_string());
    let title_line = pref_map
        .get("title_line")
        .cloned()
        .unwrap_or_else(|| "Hunter of Yharnam   •   Trophy Hunter".to_string());
    let theme = pref_map
        .get("theme")
        .cloned()
        .unwrap_or_else(|| "CyberpunkCyan".to_string());
    let steam_path = pref_map
        .get("steam_path")
        .cloned()
        .filter(|s| !s.is_empty());
    let steam_id = pref_map
        .get("steam_id")
        .cloned()
        .filter(|s| !s.is_empty());
    let export_path = pref_map
        .get("export_path")
        .cloned()
        .filter(|s| !s.is_empty());
    let auto_sync = pref_map
        .get("auto_sync")
        .and_then(|v| v.parse::<bool>().ok())
        .unwrap_or(true);
    let sync_settings = pref_map
        .get("sync_settings")
        .and_then(|v| serde_json::from_str(v).ok());

    let preferences = DatabasePreferences {
        username,
        title_line,
        theme,
        steam_path,
        steam_id,
        export_path,
        auto_sync,
        sync_settings,
    };

    // 2. Load manual games
    let mut manual_games = Vec::new();
    {
        let mut manual_stmt = conn.prepare(
            "SELECT id, name, platform, parser_type, user_dir, non_steam_appid, enabled FROM manual_games;"
        )?;
        let rows = manual_stmt.query_map([], |row| {
            Ok(ManualGameSetting {
                id: row.get(0)?,
                name: row.get(1)?,
                platform: row.get(2)?,
                parser_type: row.get(3)?,
                user_dir: row.get(4)?,
                non_steam_appid: row.get(5)?,
                enabled: row.get::<_, i64>(6)? != 0,
            })
        })?;
        for r in rows {
            manual_games.push(r?);
        }
    }

    // 3. Load games
    let has_cover_url: bool = conn
        .prepare("PRAGMA table_info(games);")
        .and_then(|mut s| {
            let mut rows = s.query([])?;
            while let Some(row) = rows.next()? {
                let col_name: String = row.get(1)?;
                if col_name == "cover_url" {
                    return Ok(true);
                }
            }
            Ok(false)
        })
        .unwrap_or(false);

    let mut games: HashMap<String, SavedGameEntry> = HashMap::new();
    {
        let select_sql = if has_cover_url {
            "SELECT id, name, platform, appid, unlocked, total, pct, platinum, playtime_minutes, last_played, source, last_scanned, base_playtime_minutes, cover_url FROM games;"
        } else {
            "SELECT id, name, platform, appid, unlocked, total, pct, platinum, playtime_minutes, last_played, source, last_scanned, base_playtime_minutes, NULL FROM games;"
        };
        let mut game_stmt = conn.prepare(select_sql)?;
        let rows = game_stmt.query_map([], |row| {
            Ok(SavedGameEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                platform: row.get(2)?,
                appid: row.get(3)?,
                unlocked: row.get::<_, i64>(4)? as u32,
                total: row.get::<_, i64>(5)? as u32,
                pct: row.get::<_, i64>(6)? as u32,
                platinum: row.get::<_, i64>(7)? != 0,
                playtime_minutes: row.get::<_, i64>(8)? as u32,
                last_played: row.get::<_, Option<i64>>(9)?.map(|v| v as u64),
                source: row.get(10)?,
                last_scanned: row.get::<_, i64>(11)? as u64,
                base_playtime_minutes: row.get::<_, Option<i64>>(12)?.unwrap_or(0) as u32,
                cover_url: row.get(13)?,
                trophies: Vec::new(),
            })
        })?;
        for r in rows {
            let entry = r?;
            games.insert(entry.id.clone(), entry);
        }
    }

    // 4. Load trophies
    {
        let mut trophy_stmt = conn.prepare(
            "SELECT game_id, CAST(id AS TEXT), name, description, grade, unlocked, unlocked_time FROM trophies ORDER BY game_id, id;"
        )?;
        let rows = trophy_stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                SavedTrophy {
                    id: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                    grade: row.get(4)?,
                    unlocked: row.get::<_, i64>(5)? != 0,
                    unlocked_time: row.get(6)?,
                },
            ))
        })?;
        for r in rows {
            let (game_id, trophy) = r?;
            if let Some(game) = games.get_mut(&game_id) {
                game.trophies.push(trophy);
            }
        }
    }

    Ok(LibraryDatabase {
        version,
        last_updated,
        preferences,
        manual_games,
        games,
    })
}

/// Query trophies for a specific game, ordered by unlocked desc, then id asc.
pub fn get_trophies_for_game(conn: &Connection, game_id: &str) -> SqliteResult<Vec<SavedTrophy>> {
    let mut stmt = conn.prepare(
        "SELECT CAST(id AS TEXT), name, description, grade, unlocked, unlocked_time FROM trophies WHERE game_id = ?1 ORDER BY unlocked DESC, id ASC;"
    )?;
    let rows = stmt.query_map(params![game_id], |row| {
        Ok(SavedTrophy {
            id: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            grade: row.get(3)?,
            unlocked: row.get::<_, i64>(4)? != 0,
            unlocked_time: row.get(5)?,
        })
    })?;
    let mut trophies = Vec::new();
    for r in rows {
        trophies.push(r?);
    }
    Ok(trophies)
}

/// Persists a list of trophies for a specific game.
pub fn save_trophies_for_game(conn: &Connection, game_id: &str, trophies: &[SavedTrophy]) -> SqliteResult<()> {
    let mut stmt = conn.prepare(
        "INSERT OR REPLACE INTO trophies (game_id, id, name, description, grade, unlocked, unlocked_time)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7);"
    )?;
    for t in trophies {
        stmt.execute(params![
            game_id,
            t.id,
            t.name,
            t.description,
            t.grade,
            if t.unlocked { 1i64 } else { 0i64 },
            t.unlocked_time,
        ])?;
    }
    Ok(())
}

/// Returns a map of all trophies grouped by game_id.
pub fn get_all_trophies(conn: &Connection) -> SqliteResult<HashMap<String, Vec<SavedTrophy>>> {
    let mut stmt = conn.prepare(
        "SELECT game_id, CAST(id AS TEXT), name, description, grade, unlocked, unlocked_time FROM trophies ORDER BY game_id, id ASC;"
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            SavedTrophy {
                id: row.get(1)?,
                name: row.get(2)?,
                description: row.get(3)?,
                grade: row.get(4)?,
                unlocked: row.get::<_, i64>(5)? != 0,
                unlocked_time: row.get(6)?,
            },
        ))
    })?;
    let mut map: HashMap<String, Vec<SavedTrophy>> = HashMap::new();
    for r in rows {
        let (game_id, trophy) = r?;
        map.entry(game_id).or_default().push(trophy);
    }
    Ok(map)
}

/// Returns total trophy count and unlocked trophy count for a game.
pub fn get_trophy_stats_for_game(conn: &Connection, game_id: &str) -> SqliteResult<(usize, usize)> {
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM trophies WHERE game_id = ?1;",
        params![game_id],
        |r| r.get(0),
    )?;
    let unlocked: i64 = conn.query_row(
        "SELECT COUNT(*) FROM trophies WHERE game_id = ?1 AND unlocked != 0;",
        params![game_id],
        |r| r.get(0),
    )?;
    Ok((total as usize, unlocked as usize))
}

/// Migrates data from an existing `library_database.json` file into the SQLite database at `db_path`.
/// If `json_path` does not exist, or the SQLite database already contains games, migration is skipped.
/// Zero data is lost: JSON data is preserved, and SQLite is populated seamlessly.
pub fn migrate_json_to_sqlite_if_needed(json_path: &Path, db_path: &Path) -> Result<(), DbError> {
    if !json_path.exists() {
        return Ok(());
    }

    if json_path == db_path {
        return Err(DbError::Migration(format!(
            "json_path and db_path point to the same file: {}",
            json_path.display()
        )));
    }

    let mut conn = open_or_create_db(db_path)?;

    // Check if SQLite database already contains games
    let game_count: i64 = conn.query_row("SELECT COUNT(*) FROM games", [], |r| r.get(0))?;
    if game_count > 0 {
        return Ok(());
    }

    // Read and parse JSON database
    let content = std::fs::read_to_string(json_path)?;
    let db: LibraryDatabase = serde_json::from_str(&content)?;

    // Populate SQLite tables
    save_library_database_to_sqlite(&mut conn, &db)?;

    Ok(())
}

/// Registered user account record stored in SQLite `users`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRecord {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub role: String,
    pub password_hash: String,
    pub api_key_hash: Option<String>,
    pub avatar_filename: Option<String>,
    pub disabled: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Server invite code metadata (the raw secret code is only shown once on creation).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteCodeRecord {
    pub id: i64,
    pub code_prefix: String,
    pub label: String,
    pub created_by: Option<i64>,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    pub max_uses: i64,
    pub uses_count: i64,
}

fn map_user_row(row: &rusqlite::Row<'_>) -> SqliteResult<UserRecord> {
    Ok(UserRecord {
        id: row.get(0)?,
        username: row.get(1)?,
        display_name: row.get(2)?,
        role: row.get(3)?,
        password_hash: row.get(4)?,
        api_key_hash: row.get(5)?,
        avatar_filename: row.get(6)?,
        disabled: row.get::<_, i64>(7)? != 0,
        created_at: row.get::<_, i64>(8)? as u64,
        updated_at: row.get::<_, i64>(9)? as u64,
    })
}

const USER_SELECT_COLS: &str = "id, username, display_name, role, password_hash, api_key_hash, avatar_filename, disabled, created_at, updated_at";

/// Returns total number of user accounts in SQLite.
pub fn count_users(conn: &Connection) -> SqliteResult<usize> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM users;", [], |r| r.get(0))?;
    Ok(count as usize)
}

/// Inserts a new user account into SQLite `users` and returns the created record.
pub fn create_user(
    conn: &Connection,
    username: &str,
    display_name: &str,
    role: &str,
    password_hash: &str,
    api_key_hash: Option<&str>,
    now: u64,
) -> SqliteResult<UserRecord> {
    conn.execute(
        "INSERT INTO users (username, display_name, role, password_hash, api_key_hash, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7);",
        params![
            username,
            display_name,
            role,
            password_hash,
            api_key_hash,
            now as i64,
            now as i64,
        ],
    )?;
    let id = conn.last_insert_rowid();
    get_user_by_id(conn, id)?.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Looks up a user account by numeric ID.
pub fn get_user_by_id(conn: &Connection, user_id: i64) -> SqliteResult<Option<UserRecord>> {
    let sql = format!("SELECT {} FROM users WHERE id = ?1;", USER_SELECT_COLS);
    conn.query_row(&sql, params![user_id], map_user_row)
        .optional()
}

/// Looks up a user account by username (case-insensitive).
pub fn get_user_by_username(conn: &Connection, username: &str) -> SqliteResult<Option<UserRecord>> {
    let sql = format!(
        "SELECT {} FROM users WHERE username = ?1 COLLATE NOCASE;",
        USER_SELECT_COLS
    );
    conn.query_row(&sql, params![username], map_user_row)
        .optional()
}

/// Looks up an active user by the SHA-256 hash of their personal API key.
pub fn get_user_by_api_key_hash(conn: &Connection, key_hash: &str) -> SqliteResult<Option<UserRecord>> {
    let sql = format!(
        "SELECT {} FROM users WHERE api_key_hash = ?1 AND disabled = 0;",
        USER_SELECT_COLS
    );
    conn.query_row(&sql, params![key_hash], map_user_row)
        .optional()
}

/// Lists all user accounts ordered by admin first, then ID ascending.
pub fn list_users(conn: &Connection) -> SqliteResult<Vec<UserRecord>> {
    let sql = format!(
        "SELECT {} FROM users ORDER BY CASE WHEN role = 'admin' THEN 0 ELSE 1 END, id ASC;",
        USER_SELECT_COLS
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], map_user_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Updates a user's password hash.
pub fn update_user_password(
    conn: &Connection,
    user_id: i64,
    password_hash: &str,
    now: u64,
) -> SqliteResult<()> {
    conn.execute(
        "UPDATE users SET password_hash = ?1, updated_at = ?2 WHERE id = ?3;",
        params![password_hash, now as i64, user_id],
    )?;
    Ok(())
}

/// Updates or clears a user's API key SHA-256 hash.
pub fn update_user_api_key_hash(
    conn: &Connection,
    user_id: i64,
    api_key_hash: Option<&str>,
    now: u64,
) -> SqliteResult<()> {
    conn.execute(
        "UPDATE users SET api_key_hash = ?1, updated_at = ?2 WHERE id = ?3;",
        params![api_key_hash, now as i64, user_id],
    )?;
    Ok(())
}

/// Updates a user's stored avatar filename.
pub fn update_user_avatar_filename(
    conn: &Connection,
    user_id: i64,
    avatar_filename: Option<&str>,
    now: u64,
) -> SqliteResult<()> {
    conn.execute(
        "UPDATE users SET avatar_filename = ?1, updated_at = ?2 WHERE id = ?3;",
        params![avatar_filename, now as i64, user_id],
    )?;
    Ok(())
}

/// Updates admin-controlled fields on a user record.
pub fn update_user_admin_fields(
    conn: &Connection,
    user_id: i64,
    display_name: &str,
    role: &str,
    disabled: bool,
    now: u64,
) -> SqliteResult<()> {
    conn.execute(
        "UPDATE users SET display_name = ?1, role = ?2, disabled = ?3, updated_at = ?4 WHERE id = ?5;",
        params![
            display_name,
            role,
            if disabled { 1i64 } else { 0i64 },
            now as i64,
            user_id
        ],
    )?;
    Ok(())
}

/// Deletes a user account and all cascading user-scoped records.
pub fn delete_user(conn: &Connection, user_id: i64) -> SqliteResult<usize> {
    conn.execute("DELETE FROM users WHERE id = ?1;", params![user_id])
}

/// Stores a new login session token hash in SQLite `sessions`.
pub fn create_session(
    conn: &Connection,
    token_hash: &str,
    user_id: i64,
    now: u64,
    expires_at: u64,
) -> SqliteResult<()> {
    conn.execute(
        "INSERT INTO sessions (token_hash, user_id, created_at, expires_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5);",
        params![token_hash, user_id, now as i64, expires_at as i64, now as i64],
    )?;
    Ok(())
}

/// Validates a session token hash, updates `last_seen_at`, and returns the active user if valid.
pub fn get_session_user(
    conn: &Connection,
    token_hash: &str,
    now: u64,
) -> SqliteResult<Option<UserRecord>> {
    let sql = format!(
        "SELECT {} FROM users u
         INNER JOIN sessions s ON s.user_id = u.id
         WHERE s.token_hash = ?1 AND s.expires_at > ?2 AND u.disabled = 0;",
        USER_SELECT_COLS
            .split(", ")
            .map(|c| format!("u.{}", c))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let user = conn
        .query_row(&sql, params![token_hash, now as i64], map_user_row)
        .optional()?;
    if user.is_some() {
        let _ = conn.execute(
            "UPDATE sessions SET last_seen_at = ?1 WHERE token_hash = ?2;",
            params![now as i64, token_hash],
        );
    }
    Ok(user)
}

/// Deletes a specific session token hash (logout).
pub fn delete_session(conn: &Connection, token_hash: &str) -> SqliteResult<()> {
    conn.execute(
        "DELETE FROM sessions WHERE token_hash = ?1;",
        params![token_hash],
    )?;
    Ok(())
}

/// Deletes all active sessions for a user (e.g., on password change or disable).
pub fn delete_user_sessions(conn: &Connection, user_id: i64) -> SqliteResult<()> {
    conn.execute("DELETE FROM sessions WHERE user_id = ?1;", params![user_id])?;
    Ok(())
}

/// Deletes expired sessions from SQLite.
pub fn prune_expired_sessions(conn: &Connection, now: u64) -> SqliteResult<()> {
    conn.execute(
        "DELETE FROM sessions WHERE expires_at <= ?1;",
        params![now as i64],
    )?;
    Ok(())
}

/// Reads a single global setting from `server_settings`.
pub fn get_server_setting(conn: &Connection, key: &str) -> SqliteResult<Option<String>> {
    conn.query_row(
        "SELECT value FROM server_settings WHERE key = ?1;",
        params![key],
        |r| r.get(0),
    )
    .optional()
}

/// Upserts a global setting in `server_settings`.
pub fn set_server_setting(conn: &Connection, key: &str, value: &str) -> SqliteResult<()> {
    conn.execute(
        "INSERT OR REPLACE INTO server_settings (key, value) VALUES (?1, ?2);",
        params![key, value],
    )?;
    Ok(())
}

/// Reads all global settings from `server_settings`.
pub fn get_all_server_settings(conn: &Connection) -> SqliteResult<HashMap<String, String>> {
    let mut stmt = conn.prepare("SELECT key, value FROM server_settings;")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = HashMap::new();
    for r in rows {
        let (k, v) = r?;
        out.insert(k, v);
    }
    Ok(out)
}

/// Creates an invite code entry in `invite_codes`.
pub fn create_invite_code(
    conn: &Connection,
    code_hash: &str,
    code_prefix: &str,
    label: &str,
    created_by: Option<i64>,
    now: u64,
    expires_at: Option<u64>,
    max_uses: i64,
) -> SqliteResult<InviteCodeRecord> {
    conn.execute(
        "INSERT INTO invite_codes (code_hash, code_prefix, label, created_by, created_at, expires_at, max_uses, uses_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0);",
        params![
            code_hash,
            code_prefix,
            label,
            created_by,
            now as i64,
            expires_at.map(|v| v as i64),
            max_uses
        ],
    )?;
    let id = conn.last_insert_rowid();
    Ok(InviteCodeRecord {
        id,
        code_prefix: code_prefix.to_string(),
        label: label.to_string(),
        created_by,
        created_at: now,
        expires_at,
        max_uses,
        uses_count: 0,
    })
}

/// Lists all invite codes ordered newest first.
pub fn list_invite_codes(conn: &Connection) -> SqliteResult<Vec<InviteCodeRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, code_prefix, label, created_by, created_at, expires_at, max_uses, uses_count
         FROM invite_codes ORDER BY id DESC;",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(InviteCodeRecord {
            id: r.get(0)?,
            code_prefix: r.get(1)?,
            label: r.get(2)?,
            created_by: r.get(3)?,
            created_at: r.get::<_, i64>(4)? as u64,
            expires_at: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
            max_uses: r.get(6)?,
            uses_count: r.get(7)?,
        })
    })?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Atomically verifies and consumes one use of an invite code. Returns `true` if valid.
pub fn consume_invite_code(conn: &mut Connection, code_hash: &str, now: u64) -> SqliteResult<bool> {
    let tx = conn.transaction()?;
    let updated = tx.execute(
        "UPDATE invite_codes
         SET uses_count = uses_count + 1
         WHERE code_hash = ?1
           AND uses_count < max_uses
           AND (expires_at IS NULL OR expires_at > ?2);",
        params![code_hash, now as i64],
    )?;
    tx.commit()?;
    Ok(updated > 0)
}

/// Deletes an invite code by ID.
pub fn delete_invite_code(conn: &Connection, id: i64) -> SqliteResult<usize> {
    conn.execute("DELETE FROM invite_codes WHERE id = ?1;", params![id])
}

/// Reads all key-value pairs for a specific user from `user_metadata`.
pub fn get_all_user_metadata(
    conn: &Connection,
    user_id: i64,
) -> SqliteResult<HashMap<String, String>> {
    let mut stmt = conn.prepare("SELECT key, value FROM user_metadata WHERE user_id = ?1;")?;
    let rows = stmt.query_map(params![user_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut map = HashMap::new();
    for r in rows {
        let (k, v) = r?;
        map.insert(k, v);
    }
    Ok(map)
}

/// Atomically applies a batch of per-user metadata upserts (`Some`) and deletions (`None`).
pub fn apply_user_metadata_batch(
    conn: &mut Connection,
    user_id: i64,
    entries: &[(&str, Option<&str>)],
) -> SqliteResult<()> {
    let tx = conn.transaction()?;
    for (key, val_opt) in entries {
        match val_opt {
            Some(val) => {
                tx.execute(
                    "INSERT OR REPLACE INTO user_metadata (user_id, key, value) VALUES (?1, ?2, ?3);",
                    params![user_id, key, val],
                )?;
            }
            None => {
                tx.execute(
                    "DELETE FROM user_metadata WHERE user_id = ?1 AND key = ?2;",
                    params![user_id, key],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(())
}

/// Purges all games, trophies, and manual game entries belonging to `user_id`.
pub fn purge_user_library_database(conn: &mut Connection, user_id: i64) -> SqliteResult<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM user_trophies WHERE user_id = ?1;", params![user_id])?;
    tx.execute("DELETE FROM user_games WHERE user_id = ?1;", params![user_id])?;
    tx.execute(
        "DELETE FROM user_manual_games WHERE user_id = ?1;",
        params![user_id],
    )?;
    tx.commit()?;
    Ok(())
}

/// Saves a user's `LibraryDatabase` snapshot atomically into user-scoped SQLite tables.
pub fn save_user_library_database(
    conn: &mut Connection,
    user_id: i64,
    db: &LibraryDatabase,
) -> SqliteResult<()> {
    let tx = conn.transaction()?;

    tx.execute(
        "DELETE FROM user_preferences WHERE user_id = ?1;",
        params![user_id],
    )?;
    {
        let mut pref_stmt = tx.prepare(
            "INSERT OR REPLACE INTO user_preferences (user_id, key, value) VALUES (?1, ?2, ?3);",
        )?;
        let sync_settings_str = db
            .preferences
            .sync_settings
            .as_ref()
            .and_then(|s| serde_json::to_string(s).ok());
        let prefs_to_save: [(&str, Option<String>); 10] = [
            ("version", Some(db.version.to_string())),
            ("last_updated", Some(db.last_updated.to_string())),
            ("username", Some(db.preferences.username.clone())),
            ("title_line", Some(db.preferences.title_line.clone())),
            ("theme", Some(db.preferences.theme.clone())),
            ("steam_path", db.preferences.steam_path.clone()),
            ("steam_id", db.preferences.steam_id.clone()),
            ("export_path", db.preferences.export_path.clone()),
            ("auto_sync", Some(db.preferences.auto_sync.to_string())),
            ("sync_settings", sync_settings_str),
        ];
        for (key, val_opt) in &prefs_to_save {
            if let Some(val) = val_opt {
                pref_stmt.execute(params![user_id, key, val])?;
            }
        }
    }

    tx.execute(
        "DELETE FROM user_manual_games WHERE user_id = ?1;",
        params![user_id],
    )?;
    {
        let mut manual_stmt = tx.prepare(
            "INSERT OR REPLACE INTO user_manual_games (user_id, id, name, platform, parser_type, user_dir, non_steam_appid, enabled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8);",
        )?;
        for m in &db.manual_games {
            manual_stmt.execute(params![
                user_id,
                m.id,
                m.name,
                m.platform,
                m.parser_type,
                m.user_dir,
                m.non_steam_appid,
                if m.enabled { 1i64 } else { 0i64 },
            ])?;
        }
    }

    tx.execute(
        "DELETE FROM user_trophies WHERE user_id = ?1;",
        params![user_id],
    )?;
    tx.execute("DELETE FROM user_games WHERE user_id = ?1;", params![user_id])?;
    {
        let mut game_stmt = tx.prepare(
            "INSERT OR REPLACE INTO user_games (user_id, id, name, platform, appid, unlocked, total, pct, platinum, playtime_minutes, last_played, source, last_scanned, base_playtime_minutes, cover_url)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15);",
        )?;
        let mut trophy_stmt = tx.prepare(
            "INSERT OR REPLACE INTO user_trophies (user_id, game_id, id, name, description, grade, unlocked, unlocked_time)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8);",
        )?;
        for game in db.games.values() {
            game_stmt.execute(params![
                user_id,
                game.id,
                game.name,
                game.platform,
                game.appid,
                game.unlocked as i64,
                game.total as i64,
                game.pct as i64,
                if game.platinum { 1i64 } else { 0i64 },
                game.playtime_minutes as i64,
                game.last_played.map(|v| v as i64),
                game.source,
                game.last_scanned as i64,
                game.base_playtime_minutes as i64,
                game.cover_url,
            ])?;
            for trophy in &game.trophies {
                trophy_stmt.execute(params![
                    user_id,
                    game.id,
                    trophy.id,
                    trophy.name,
                    trophy.description,
                    trophy.grade,
                    if trophy.unlocked { 1i64 } else { 0i64 },
                    trophy.unlocked_time,
                ])?;
            }
        }
    }

    tx.commit()?;
    Ok(())
}

/// Loads a user's `LibraryDatabase` from user-scoped SQLite tables.
pub fn load_user_library_database(
    conn: &Connection,
    user_id: i64,
    default_username: &str,
) -> SqliteResult<LibraryDatabase> {
    let mut pref_map = HashMap::new();
    {
        let mut pref_stmt =
            conn.prepare("SELECT key, value FROM user_preferences WHERE user_id = ?1;")?;
        let rows = pref_stmt.query_map(params![user_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for r in rows {
            let (k, v) = r?;
            pref_map.insert(k, v);
        }
    }

    let version = pref_map
        .get("version")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1);
    let last_updated = pref_map
        .get("last_updated")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let username = pref_map
        .get("username")
        .cloned()
        .unwrap_or_else(|| default_username.to_string());
    let title_line = pref_map
        .get("title_line")
        .cloned()
        .unwrap_or_else(|| "Trophy Hunter".to_string());
    let theme = pref_map
        .get("theme")
        .cloned()
        .unwrap_or_else(|| "CyberpunkCyan".to_string());
    let preferences = DatabasePreferences {
        username,
        title_line,
        theme,
        steam_path: pref_map.get("steam_path").cloned().filter(|s| !s.is_empty()),
        steam_id: pref_map.get("steam_id").cloned().filter(|s| !s.is_empty()),
        export_path: pref_map.get("export_path").cloned().filter(|s| !s.is_empty()),
        auto_sync: pref_map
            .get("auto_sync")
            .and_then(|v| v.parse::<bool>().ok())
            .unwrap_or(true),
        sync_settings: pref_map
            .get("sync_settings")
            .and_then(|v| serde_json::from_str(v).ok()),
    };

    let mut manual_games = Vec::new();
    {
        let mut manual_stmt = conn.prepare(
            "SELECT id, name, platform, parser_type, user_dir, non_steam_appid, enabled
             FROM user_manual_games WHERE user_id = ?1;",
        )?;
        let rows = manual_stmt.query_map(params![user_id], |row| {
            Ok(ManualGameSetting {
                id: row.get(0)?,
                name: row.get(1)?,
                platform: row.get(2)?,
                parser_type: row.get(3)?,
                user_dir: row.get(4)?,
                non_steam_appid: row.get(5)?,
                enabled: row.get::<_, i64>(6)? != 0,
            })
        })?;
        for r in rows {
            manual_games.push(r?);
        }
    }

    let mut games: HashMap<String, SavedGameEntry> = HashMap::new();
    {
        let mut game_stmt = conn.prepare(
            "SELECT id, name, platform, appid, unlocked, total, pct, platinum, playtime_minutes, last_played, source, last_scanned, base_playtime_minutes, cover_url
             FROM user_games WHERE user_id = ?1;",
        )?;
        let rows = game_stmt.query_map(params![user_id], |row| {
            Ok(SavedGameEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                platform: row.get(2)?,
                appid: row.get(3)?,
                unlocked: row.get::<_, i64>(4)? as u32,
                total: row.get::<_, i64>(5)? as u32,
                pct: row.get::<_, i64>(6)? as u32,
                platinum: row.get::<_, i64>(7)? != 0,
                playtime_minutes: row.get::<_, i64>(8)? as u32,
                last_played: row.get::<_, Option<i64>>(9)?.map(|v| v as u64),
                source: row.get(10)?,
                last_scanned: row.get::<_, i64>(11)? as u64,
                base_playtime_minutes: row.get::<_, Option<i64>>(12)?.unwrap_or(0) as u32,
                cover_url: row.get(13)?,
                trophies: Vec::new(),
            })
        })?;
        for r in rows {
            let entry = r?;
            games.insert(entry.id.clone(), entry);
        }
    }

    {
        let mut trophy_stmt = conn.prepare(
            "SELECT game_id, CAST(id AS TEXT), name, description, grade, unlocked, unlocked_time
             FROM user_trophies WHERE user_id = ?1 ORDER BY game_id, id;",
        )?;
        let rows = trophy_stmt.query_map(params![user_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                SavedTrophy {
                    id: row.get(1)?,
                    name: row.get(2)?,
                    description: row.get(3)?,
                    grade: row.get(4)?,
                    unlocked: row.get::<_, i64>(5)? != 0,
                    unlocked_time: row.get(6)?,
                },
            ))
        })?;
        for r in rows {
            let (game_id, trophy) = r?;
            if let Some(game) = games.get_mut(&game_id) {
                game.trophies.push(trophy);
            }
        }
    }

    Ok(LibraryDatabase {
        version,
        last_updated,
        preferences,
        manual_games,
        games,
    })
}

/// Checks whether single-user legacy tables contain any data to migrate.
pub fn has_legacy_single_user_data(conn: &Connection) -> SqliteResult<bool> {
    let g: i64 = conn.query_row("SELECT COUNT(*) FROM games;", [], |r| r.get(0))?;
    let m: i64 = conn.query_row("SELECT COUNT(*) FROM metadata;", [], |r| r.get(0))?;
    let p: i64 = conn.query_row("SELECT COUNT(*) FROM preferences;", [], |r| r.get(0))?;
    let mg: i64 = conn.query_row("SELECT COUNT(*) FROM manual_games;", [], |r| r.get(0))?;
    Ok(g > 0 || m > 0 || p > 0 || mg > 0)
}

/// Atomically migrates existing single-user data into an initial Admin account inside `users` and `user_*` tables.
/// No-op if `users` already has at least one row. Preserves legacy tables untouched as rollback safety.
pub fn migrate_legacy_data_to_admin(
    conn: &mut Connection,
    username: &str,
    display_name: &str,
    password_hash: &str,
    api_key_hash: Option<&str>,
    avatar_filename: Option<&str>,
    now: u64,
) -> SqliteResult<Option<UserRecord>> {
    let tx = conn.transaction()?;
    let existing_users: i64 = tx.query_row("SELECT COUNT(*) FROM users;", [], |r| r.get(0))?;
    if existing_users > 0 {
        tx.commit()?;
        return Ok(None);
    }

    tx.execute(
        "INSERT INTO users (username, display_name, role, password_hash, api_key_hash, avatar_filename, created_at, updated_at)
         VALUES (?1, ?2, 'admin', ?3, ?4, ?5, ?6, ?7);",
        params![
            username,
            display_name,
            password_hash,
            api_key_hash,
            avatar_filename,
            now as i64,
            now as i64
        ],
    )?;
    let admin_id = tx.last_insert_rowid();

    tx.execute(
        "INSERT OR REPLACE INTO user_games
         (user_id, id, name, platform, appid, unlocked, total, pct, platinum, base_playtime_minutes, playtime_minutes, last_played, source, last_scanned, cover_url)
         SELECT ?1, id, name, platform, appid, unlocked, total, pct, platinum, base_playtime_minutes, playtime_minutes, last_played, source, last_scanned, cover_url
         FROM games;",
        params![admin_id],
    )?;

    tx.execute(
        "INSERT OR REPLACE INTO user_trophies
         (user_id, game_id, id, name, description, grade, unlocked, unlocked_time)
         SELECT ?1, game_id, CAST(id AS TEXT), name, description, grade, unlocked, unlocked_time
         FROM trophies;",
        params![admin_id],
    )?;

    tx.execute(
        "INSERT OR REPLACE INTO user_preferences (user_id, key, value)
         SELECT ?1, key, value FROM preferences;",
        params![admin_id],
    )?;

    tx.execute(
        "INSERT OR REPLACE INTO user_manual_games
         (user_id, id, name, platform, parser_type, user_dir, non_steam_appid, enabled)
         SELECT ?1, id, name, platform, parser_type, user_dir, non_steam_appid, enabled
         FROM manual_games;",
        params![admin_id],
    )?;

    tx.execute(
        "INSERT OR REPLACE INTO user_metadata (user_id, key, value)
         SELECT ?1, key, value FROM metadata;",
        params![admin_id],
    )?;

    tx.execute(
        "INSERT OR IGNORE INTO server_settings (key, value) VALUES ('default_username', ?1);",
        params![username],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO server_settings (key, value) VALUES ('registration_mode', 'closed');",
        [],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO server_settings (key, value) VALUES ('allow_user_lan_s3', 'false');",
        [],
    )?;

    tx.commit()?;

    get_user_by_id(conn, admin_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::SyncMode;

    fn sample_database() -> LibraryDatabase {
        let mut games = HashMap::new();
        games.insert(
            "1086940".to_string(),
            SavedGameEntry {
                id: "1086940".to_string(),
                name: "Baldur's Gate 3".to_string(),
                platform: "Steam".to_string(),
                appid: Some("1086940".to_string()),
                unlocked: 54,
                total: 54,
                pct: 100,
                platinum: true,
                base_playtime_minutes: 0,
                playtime_minutes: 14500,
                last_played: Some(1732000000),
                source: "steam".to_string(),
                last_scanned: 1732000100,
                cover_url: None,
                trophies: vec![
                    SavedTrophy {
                        id: "1".to_string(),
                        name: "All's Well That Ends Well".to_string(),
                        description: "Complete the game".to_string(),
                        grade: "Gold".to_string(),
                        unlocked: true,
                        unlocked_time: Some(1732000050),
                    },
                    SavedTrophy {
                        id: "2".to_string(),
                        name: "Absolute Power".to_string(),
                        description: "Take control of the Netherbrain".to_string(),
                        grade: "Silver".to_string(),
                        unlocked: true,
                        unlocked_time: Some(1731999900),
                    },
                ],
            },
        );

        games.insert(
            "1245620".to_string(),
            SavedGameEntry {
                id: "1245620".to_string(),
                name: "ELDEN RING".to_string(),
                platform: "Steam".to_string(),
                appid: Some("1245620".to_string()),
                unlocked: 42,
                total: 42,
                pct: 100,
                platinum: true,
                base_playtime_minutes: 0,
                playtime_minutes: 8400,
                last_played: Some(1732100000),
                source: "steam".to_string(),
                last_scanned: 1732100500,
                cover_url: None,
                trophies: vec![SavedTrophy {
                    id: "1".to_string(),
                    name: "Elden Ring".to_string(),
                    description: "Obtained all achievements".to_string(),
                    grade: String::new(),
                    unlocked: true,
                    unlocked_time: Some(1732100400),
                }],
            },
        );

        LibraryDatabase {
            version: 2,
            last_updated: 1732100600,
            preferences: DatabasePreferences {
                username: "MohandL3G".to_string(),
                title_line: "Master Achiever".to_string(),
                theme: "Gold".to_string(),
                steam_path: Some("/home/mohand/.steam/steam".to_string()),
                steam_id: Some("76561198000000000".to_string()),
                export_path: Some("/tmp/export".to_string()),
                auto_sync: true,
                sync_settings: Some(crate::storage::SyncSettings {
                    enabled: true,
                    server_url: "https://vault.mohandl3g.ly".to_string(),
                    api_key: "vault-secret".to_string(),
                    auto_sync_on_exit: true,
                    last_sync_timestamp: Some(1732100000),
                    last_sync_status: Some("Success".to_string()),
                    sync_mode: SyncMode::Full,
                }),
            },
            manual_games: Vec::new(),
            games,
        }
    }

    #[test]
    fn test_schema_initialization_in_memory() {
        let conn = open_in_memory_db().expect("in-memory db must initialize cleanly");
        assert!(is_db_empty(&conn).expect("new db should be empty"));
        assert_eq!(get_game_count(&conn).expect("game count must be 0"), 0);

        // Verify tables exist
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name;")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .filter_map(Result::ok)
            .collect();

        assert!(tables.contains(&"games".to_string()));
        assert!(tables.contains(&"trophies".to_string()));
        assert!(tables.contains(&"preferences".to_string()));
        assert!(tables.contains(&"manual_games".to_string()));
    }

    #[test]
    fn test_save_and_load_library_database_roundtrip() {
        let mut conn = open_in_memory_db().expect("in-memory db open failed");
        let sample = sample_database();

        save_library_database_to_sqlite(&mut conn, &sample)
            .expect("saving library database must succeed");

        assert!(!is_db_empty(&conn).unwrap());
        assert_eq!(get_game_count(&conn).unwrap(), 2);

        let loaded = load_library_database_from_sqlite(&conn)
            .expect("loading library database must succeed");

        assert_eq!(loaded.version, sample.version);
        assert_eq!(loaded.last_updated, sample.last_updated);
        assert_eq!(loaded.preferences.username, sample.preferences.username);
        assert_eq!(loaded.preferences.title_line, sample.preferences.title_line);
        assert_eq!(loaded.preferences.theme, sample.preferences.theme);
        assert_eq!(loaded.preferences.steam_path, sample.preferences.steam_path);
        assert_eq!(loaded.preferences.steam_id, sample.preferences.steam_id);
        assert_eq!(
            loaded.preferences.export_path,
            sample.preferences.export_path
        );
        assert_eq!(loaded.preferences.auto_sync, sample.preferences.auto_sync);

        let sync_loaded = loaded.preferences.sync_settings.expect("sync_settings must be Some");
        let sync_sample = sample.preferences.sync_settings.unwrap();
        assert_eq!(sync_loaded.enabled, sync_sample.enabled);
        assert_eq!(sync_loaded.server_url, sync_sample.server_url);
        assert_eq!(sync_loaded.api_key, sync_sample.api_key);
        assert_eq!(sync_loaded.sync_mode, sync_sample.sync_mode);

        assert_eq!(loaded.manual_games.len(), sample.manual_games.len());

        assert_eq!(loaded.games.len(), sample.games.len());
        let bg3 = loaded.games.get("1086940").expect("BG3 must be present");
        assert_eq!(bg3.name, "Baldur's Gate 3");
        assert_eq!(bg3.unlocked, 54);
        assert_eq!(bg3.total, 54);
        assert!(bg3.platinum);
        assert_eq!(bg3.playtime_minutes, 14500);
        assert_eq!(bg3.trophies.len(), 2);
        assert_eq!(bg3.trophies[0].name, "All's Well That Ends Well");

        let er = loaded.games.get("1245620").expect("ELDEN RING must be present");
        assert_eq!(er.name, "ELDEN RING");
        assert_eq!(er.unlocked, 42);
        assert_eq!(er.trophies.len(), 1);
        assert_eq!(er.trophies[0].grade, "");
    }

    #[test]
    fn test_purge_sqlite_database() {
        let mut conn = open_in_memory_db().unwrap();
        let sample = sample_database();

        save_library_database_to_sqlite(&mut conn, &sample).unwrap();
        assert_eq!(get_game_count(&conn).unwrap(), 2);

        purge_sqlite_database(&mut conn).unwrap();
        assert_eq!(get_game_count(&conn).unwrap(), 0);

        // Games and manual games cleared
        let loaded = load_library_database_from_sqlite(&conn).unwrap();
        assert!(loaded.games.is_empty());
        assert!(loaded.manual_games.is_empty());
        // Preferences retained
        assert_eq!(loaded.preferences.username, "MohandL3G");
    }

    #[test]
    fn test_migration_from_json_to_sqlite() {
        let temp_dir = std::env::temp_dir().join(format!(
            "trophyvault_test_mig_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&temp_dir);

        let json_path = temp_dir.join("library_database.json");
        let db_path = temp_dir.join("library_database.db");

        let sample = sample_database();
        let json_content = serde_json::to_string_pretty(&sample).unwrap();
        std::fs::write(&json_path, json_content).unwrap();

        // 1. Run migration
        let result = migrate_json_to_sqlite_if_needed(&json_path, &db_path);
        assert!(result.is_ok(), "migration should succeed: {:?}", result);

        // 2. Open DB and verify content matches
        let conn = open_or_create_db(&db_path).unwrap();
        let loaded = load_library_database_from_sqlite(&conn).unwrap();
        assert_eq!(loaded.games.len(), 2);
        assert_eq!(loaded.preferences.username, "MohandL3G");
        assert_eq!(loaded.manual_games.len(), 0);

        // 3. Re-running migration is idempotent and does not corrupt or overwrite
        let result2 = migrate_json_to_sqlite_if_needed(&json_path, &db_path);
        assert!(result2.is_ok());
        let count = get_game_count(&conn).unwrap();
        assert_eq!(count, 2);

        // Cleanup
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_migration_skipped_when_json_missing() {
        let temp_dir = std::env::temp_dir().join(format!(
            "trophyvault_test_missing_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let json_path = temp_dir.join("non_existent.json");
        let db_path = temp_dir.join("library.db");

        let res = migrate_json_to_sqlite_if_needed(&json_path, &db_path);
        assert!(res.is_ok());
        assert!(!db_path.exists());
    }

    #[test]
    fn test_migration_does_not_overwrite_existing_sqlite_data() {
        let temp_dir = std::env::temp_dir().join(format!(
            "trophyvault_test_no_overwrite_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&temp_dir);

        let json_path = temp_dir.join("library_database.json");
        let db_path = temp_dir.join("library_database.db");

        // Create SQLite database with 1 game
        let mut conn = open_or_create_db(&db_path).unwrap();
        let mut initial_db = sample_database();
        initial_db.games.remove("1245620"); // only BG3 in sqlite
        save_library_database_to_sqlite(&mut conn, &initial_db).unwrap();
        assert_eq!(get_game_count(&conn).unwrap(), 1);

        // Write JSON with 2 games
        let full_db = sample_database();
        std::fs::write(&json_path, serde_json::to_string(&full_db).unwrap()).unwrap();

        // Run migration - should be skipped because SQLite already has games
        let res = migrate_json_to_sqlite_if_needed(&json_path, &db_path);
        assert!(res.is_ok());

        // Verify count remains 1
        assert_eq!(get_game_count(&conn).unwrap(), 1);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_trophies_query_helpers() {
        let conn = open_in_memory_db().unwrap();
        let trophies = vec![
            SavedTrophy {
                id: "0".to_string(),
                name: "Elden Ring".to_string(),
                description: "Obtained all achievements".to_string(),
                grade: String::new(),
                unlocked: true,
                unlocked_time: Some(1730000000),
            },
            SavedTrophy {
                id: "1".to_string(),
                name: "Shardbearer Godrick".to_string(),
                description: "Defeated Shardbearer Godrick".to_string(),
                grade: String::new(),
                unlocked: false,
                unlocked_time: None,
            },
        ];

        save_trophies_for_game(&conn, "1245620", &trophies).unwrap();

        let queried = get_trophies_for_game(&conn, "1245620").unwrap();
        assert_eq!(queried.len(), 2);
        // Unlocked should be first due to ORDER BY unlocked DESC
        assert_eq!(queried[0].id, "0");
        assert!(queried[0].unlocked);
        assert_eq!(queried[1].id, "1");
        assert!(!queried[1].unlocked);

        let stats = get_trophy_stats_for_game(&conn, "1245620").unwrap();
        assert_eq!(stats, (2, 1)); // (total, unlocked)

        let all = get_all_trophies(&conn).unwrap();
        assert!(all.contains_key("1245620"));
        assert_eq!(all["1245620"].len(), 2);
    }

    #[test]
    fn test_load_library_database_with_legacy_integer_trophy_id() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE games (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                platform TEXT NOT NULL,
                appid TEXT,
                unlocked INTEGER NOT NULL DEFAULT 0,
                total INTEGER NOT NULL DEFAULT 0,
                pct INTEGER NOT NULL DEFAULT 0,
                platinum INTEGER NOT NULL DEFAULT 0,
                base_playtime_minutes INTEGER NOT NULL DEFAULT 0,
                playtime_minutes INTEGER NOT NULL DEFAULT 0,
                last_played INTEGER,
                source TEXT NOT NULL DEFAULT '',
                last_scanned INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE trophies (
                id INTEGER NOT NULL,
                game_id TEXT NOT NULL,
                name TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                grade TEXT NOT NULL DEFAULT '',
                unlocked INTEGER NOT NULL DEFAULT 0,
                unlocked_time INTEGER,
                PRIMARY KEY (game_id, id)
            );

            CREATE TABLE preferences (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE manual_games (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL DEFAULT '',
                platform TEXT NOT NULL DEFAULT '',
                parser_type TEXT NOT NULL DEFAULT '',
                user_dir TEXT NOT NULL DEFAULT '',
                non_steam_appid TEXT,
                enabled INTEGER NOT NULL DEFAULT 1
            );

            INSERT INTO games (id, name, platform, unlocked, total, pct, platinum, playtime_minutes, source, last_scanned)
            VALUES ('bb', 'Bloodborne', 'PlayStation', 1, 1, 100, 1, 3600, 'manual', 1700000000);

            INSERT INTO trophies (id, game_id, name, description, grade, unlocked, unlocked_time)
            VALUES (42, 'bb', 'Great One', 'Defeated boss', 'Gold', 1, 1700000100);
            ",
        )
        .unwrap();

        let db = load_library_database_from_sqlite(&conn).expect("Must load even with INTEGER trophy id");
        let game = db.games.get("bb").expect("Game must exist");
        assert_eq!(game.trophies.len(), 1);
        assert_eq!(game.trophies[0].id, "42");
        assert_eq!(game.trophies[0].name, "Great One");
        assert!(game.trophies[0].unlocked);

        let trophies = get_trophies_for_game(&conn, "bb").expect("get_trophies_for_game must succeed");
        assert_eq!(trophies.len(), 1);
        assert_eq!(trophies[0].id, "42");
    }

    #[test]
    fn test_metadata_table_crud_and_purge_retention() {
        let mut conn = open_in_memory_db().unwrap();
        set_metadata(&conn, "steam_id", "76561198423209668").unwrap();
        set_metadata(&conn, "cloudredirect_api_url", "https://cr.example.com").unwrap();

        assert_eq!(
            get_metadata(&conn, "steam_id").unwrap().as_deref(),
            Some("76561198423209668")
        );

        apply_metadata_batch(
            &mut conn,
            &[
                ("steam_sync_cooldown_secs", Some("300")),
                ("cloudredirect_api_url", None),
            ],
        )
        .unwrap();

        let all = get_all_metadata(&conn).unwrap();
        assert_eq!(all.get("steam_id").map(String::as_str), Some("76561198423209668"));
        assert_eq!(all.get("steam_sync_cooldown_secs").map(String::as_str), Some("300"));
        assert!(!all.contains_key("cloudredirect_api_url"));

        purge_sqlite_database(&mut conn).unwrap();
        assert_eq!(
            get_metadata(&conn, "steam_id").unwrap().as_deref(),
            Some("76561198423209668")
        );

        delete_metadata(&conn, "steam_id").unwrap();
        assert_eq!(get_metadata(&conn, "steam_id").unwrap(), None);
    }

    #[test]
    fn test_multi_user_crud_isolation_and_sessions() {
        let mut conn = open_in_memory_db().unwrap();
        assert_eq!(count_users(&conn).unwrap(), 0);
        assert!(!has_legacy_single_user_data(&conn).unwrap());

        let alice = create_user(&conn, "Alice", "Alice Hunter", "admin", "hash-a", Some("key-a"), 1000).unwrap();
        let bob = create_user(&conn, "Bob", "Bob Hunter", "user", "hash-b", None, 1000).unwrap();
        assert_eq!(count_users(&conn).unwrap(), 2);
        assert_eq!(get_user_by_username(&conn, "alice").unwrap().unwrap().id, alice.id);

        let mut alice_db = sample_database();
        alice_db.games.retain(|k, _| k == "1086940");
        save_user_library_database(&mut conn, alice.id, &alice_db).unwrap();

        let mut bob_db = sample_database();
        bob_db.games.retain(|k, _| k == "1245620");
        save_user_library_database(&mut conn, bob.id, &bob_db).unwrap();

        let loaded_a = load_user_library_database(&conn, alice.id, "Alice").unwrap();
        let loaded_b = load_user_library_database(&conn, bob.id, "Bob").unwrap();
        assert_eq!(loaded_a.games.len(), 1);
        assert!(loaded_a.games.contains_key("1086940"));
        assert_eq!(loaded_b.games.len(), 1);
        assert!(loaded_b.games.contains_key("1245620"));

        create_session(&conn, "tok-hash-1", alice.id, 1000, 2000).unwrap();
        assert!(get_session_user(&conn, "tok-hash-1", 1500).unwrap().is_some());
        assert!(get_session_user(&conn, "tok-hash-1", 2500).unwrap().is_none());

        delete_user(&conn, bob.id).unwrap();
        assert_eq!(count_users(&conn).unwrap(), 1);
        assert_eq!(load_user_library_database(&conn, alice.id, "Alice").unwrap().games.len(), 1);
    }

    #[test]
    fn test_legacy_single_user_migration_to_admin() {
        let mut conn = open_in_memory_db().unwrap();
        let sample_db = sample_database();
        save_library_database_to_sqlite(&mut conn, &sample_db).unwrap();
        set_metadata(&conn, "steam_id", "76561198423209668").unwrap();
        assert!(has_legacy_single_user_data(&conn).unwrap());

        let admin = migrate_legacy_data_to_admin(
            &mut conn,
            "MohandL3G",
            "MohandL3G",
            "argon-hash",
            Some("api-hash"),
            Some("1.png"),
            1700000000,
        )
        .unwrap()
        .expect("admin created");

        assert_eq!(admin.username, "MohandL3G");
        assert_eq!(admin.role, "admin");
        let loaded = load_user_library_database(&conn, admin.id, "MohandL3G").unwrap();
        assert_eq!(loaded.games.len(), sample_db.games.len());
        let meta = get_all_user_metadata(&conn, admin.id).unwrap();
        assert_eq!(meta.get("steam_id").map(String::as_str), Some("76561198423209668"));
        assert_eq!(get_server_setting(&conn, "default_username").unwrap().as_deref(), Some("MohandL3G"));

        // Second migration call is a no-op
        assert!(migrate_legacy_data_to_admin(&mut conn, "Other", "Other", "h", None, None, 1).unwrap().is_none());
    }
}
