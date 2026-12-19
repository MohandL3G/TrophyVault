//! CloudRedirect RustFS S3 ingestion client and monotonic Steam/offline merge logic.
//!
//! Reads CloudRedirect's S3 bucket directly via AWS SigV4 GET (`<account_id>/0/stats.json`
//! and per-AppID `<account_id>/<appid>/stats.json`), merges higher playtime, `last_played`,
//! and unlocked achievements monotonically into Steam entries, and resolves missing AppIDs
//! via Steam `GetSchemaForGame` or public Steam Store `appdetails`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use hmac::{Hmac, KeyInit, Mac};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, HOST};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use trophyvault_core::storage::{LibraryDatabase, SavedGameEntry, SavedTrophy};

use crate::security::{
    scrub_url_secrets, validate_numeric_id, validate_s3_bucket, validate_s3_endpoint,
};
use crate::state::{current_timestamp, SharedState};
use crate::steam::{build_trophies_from_steam, SteamClient};

type HmacSha256 = Hmac<Sha256>;

const S3_REQUEST_TIMEOUT_SECS: u64 = 15;
const DEFAULT_S3_REGION: &str = "us-east-1";
const DEFAULT_STORE_API_BASE: &str = "https://store.steampowered.com";
const CLOUDREDIRECT_CONCURRENCY: usize = 6;

#[derive(Debug)]
pub enum CloudRedirectError {
    Http(String),
    Unauthorized(String),
    Parse(String),
    InvalidConfig(String),
}

impl std::fmt::Display for CloudRedirectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CloudRedirectError::Http(msg) => write!(f, "CloudRedirect S3 HTTP error: {}", msg),
            CloudRedirectError::Unauthorized(msg) => {
                write!(f, "CloudRedirect S3 unauthorized: {}", msg)
            }
            CloudRedirectError::Parse(msg) => write!(f, "CloudRedirect parse error: {}", msg),
            CloudRedirectError::InvalidConfig(msg) => {
                write!(f, "CloudRedirect configuration error: {}", msg)
            }
        }
    }
}

impl std::error::Error for CloudRedirectError {}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CloudRedirectPlaytime {
    #[serde(default)]
    pub minutes_forever: u32,
    #[serde(default)]
    pub last_played: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CloudRedirectAchBlock {
    #[serde(default)]
    pub stat_id: u32,
    #[serde(default)]
    pub bits: u64,
    #[serde(default)]
    pub unlock_times: Vec<u64>,
    #[serde(default)]
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CloudRedirectMasterEntry {
    #[serde(default)]
    pub playtime: CloudRedirectPlaytime,
    #[serde(default)]
    pub achievements: Vec<CloudRedirectAchBlock>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CloudRedirectGameStats {
    #[serde(default)]
    pub achievements: Vec<CloudRedirectAchBlock>,
}

#[derive(Debug, Clone)]
pub struct ResolvedAppInfo {
    pub name: String,
    pub cover_url: Option<String>,
    pub trophies: Vec<SavedTrophy>,
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex_lower(&hasher.finalize())
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> Result<Vec<u8>, CloudRedirectError> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|e| CloudRedirectError::InvalidConfig(e.to_string()))?;
    mac.update(msg);
    Ok(mac.finalize().into_bytes().to_vec())
}

fn extract_host_and_prefix(endpoint: &str) -> Result<(String, String), CloudRedirectError> {
    let without_scheme = endpoint
        .trim()
        .trim_end_matches('/')
        .strip_prefix("https://")
        .or_else(|| endpoint.trim().trim_end_matches('/').strip_prefix("http://"))
        .ok_or_else(|| {
            CloudRedirectError::InvalidConfig(
                "S3 endpoint must start with http:// or https://".to_string(),
            )
        })?;

    match without_scheme.split_once('/') {
        Some((host, path)) if !host.is_empty() => Ok((
            host.to_string(),
            format!("/{}", path.trim_matches('/')),
        )),
        None if !without_scheme.is_empty() => Ok((without_scheme.to_string(), String::new())),
        _ => Err(CloudRedirectError::InvalidConfig(
            "Invalid S3 endpoint URL".to_string(),
        )),
    }
}

/// Pure-Rust AWS SigV4 path-style S3 client for RustFS.
#[derive(Clone)]
pub struct CloudRedirectS3Client {
    http: reqwest::Client,
    endpoint: String,
    host_header: String,
    base_path: String,
    bucket: String,
    access_key: String,
    secret_key: String,
}

impl CloudRedirectS3Client {
    pub fn new(
        endpoint: impl Into<String>,
        bucket: impl Into<String>,
        access_key: impl Into<String>,
        secret_key: impl Into<String>,
    ) -> Result<Self, CloudRedirectError> {
        let ep = validate_s3_endpoint(&endpoint.into())
            .map_err(CloudRedirectError::InvalidConfig)?;
        let bucket_clean = validate_s3_bucket(&bucket.into())
            .map_err(CloudRedirectError::InvalidConfig)?;
        let ak = access_key.into().trim().to_string();
        let sk = secret_key.into().trim().to_string();

        if ak.is_empty() || sk.is_empty() {
            return Err(CloudRedirectError::InvalidConfig(
                "CloudRedirect S3 access key and secret key are required".to_string(),
            ));
        }

        let (host_header, base_path) = extract_host_and_prefix(&ep)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(S3_REQUEST_TIMEOUT_SECS))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("TrophyVault/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| {
                CloudRedirectError::Http(scrub_url_secrets(&e.without_url().to_string()))
            })?;

        Ok(Self {
            http,
            endpoint: ep,
            host_header,
            base_path,
            bucket: bucket_clean,
            access_key: ak,
            secret_key: sk,
        })
    }

    /// Computes AWS SigV4 signed GET headers for `/{bucket}/{object_key}`.
    pub fn build_signed_get_headers(
        &self,
        object_key: &str,
        now_utc: chrono::DateTime<Utc>,
    ) -> Result<(String, HeaderMap), CloudRedirectError> {
        let clean_key = object_key.trim_start_matches('/');
        let rel_path = if self.base_path.is_empty() {
            format!("/{}/{}", self.bucket, clean_key)
        } else {
            format!("{}/{}/{}", self.base_path, self.bucket, clean_key)
        };
        let url = format!("{}/{}/{}", self.endpoint, self.bucket, clean_key);

        let amz_date = now_utc.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now_utc.format("%Y%m%d").to_string();
        let payload_hash = sha256_hex(b"");

        let canonical_headers = format!(
            "host:{}\nx-amz-content-sha256:{}\nx-amz-date:{}\n",
            self.host_header, payload_hash, amz_date
        );
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";
        let canonical_request = format!(
            "GET\n{}\n\n{}\n{}\n{}",
            rel_path, canonical_headers, signed_headers, payload_hash
        );

        let scope = format!("{}/{}/s3/aws4_request", date_stamp, DEFAULT_S3_REGION);
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{}\n{}\n{}",
            amz_date,
            scope,
            sha256_hex(canonical_request.as_bytes())
        );

        let k_secret = format!("AWS4{}", self.secret_key);
        let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes())?;
        let k_region = hmac_sha256(&k_date, DEFAULT_S3_REGION.as_bytes())?;
        let k_service = hmac_sha256(&k_region, b"s3")?;
        let k_signing = hmac_sha256(&k_service, b"aws4_request")?;
        let sig = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes())?);

        let auth = format!(
            "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
            self.access_key, scope, signed_headers, sig
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            HOST,
            HeaderValue::from_str(&self.host_header)
                .map_err(|e| CloudRedirectError::InvalidConfig(e.to_string()))?,
        );
        headers.insert(
            "x-amz-date",
            HeaderValue::from_str(&amz_date)
                .map_err(|e| CloudRedirectError::InvalidConfig(e.to_string()))?,
        );
        headers.insert(
            "x-amz-content-sha256",
            HeaderValue::from_str(&payload_hash)
                .map_err(|e| CloudRedirectError::InvalidConfig(e.to_string()))?,
        );
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&auth)
                .map_err(|e| CloudRedirectError::InvalidConfig(e.to_string()))?,
        );

        Ok((url, headers))
    }

    pub async fn get_object_optional(
        &self,
        object_key: &str,
    ) -> Result<Option<Vec<u8>>, CloudRedirectError> {
        let (url, headers) = self.build_signed_get_headers(object_key, Utc::now())?;
        let resp = self
            .http
            .get(&url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| {
                CloudRedirectError::Http(scrub_url_secrets(&e.without_url().to_string()))
            })?;

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(CloudRedirectError::Unauthorized(format!(
                "S3 GET '{}' returned HTTP {}",
                object_key, status
            )));
        }
        if !status.is_success() {
            return Err(CloudRedirectError::Http(format!(
                "S3 GET '{}' returned HTTP {}",
                object_key, status
            )));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| CloudRedirectError::Http(e.to_string()))?;
        Ok(Some(bytes.to_vec()))
    }

    pub async fn fetch_master_stats(
        &self,
        account_id: &str,
    ) -> Result<HashMap<String, CloudRedirectMasterEntry>, CloudRedirectError> {
        let clean_acc = validate_numeric_id(account_id, "account ID")
            .map_err(CloudRedirectError::InvalidConfig)?;
        let key = format!("{}/0/stats.json", clean_acc);
        let Some(bytes) = self.get_object_optional(&key).await? else {
            return Ok(HashMap::new());
        };
        serde_json::from_slice(&bytes).map_err(|e| {
            CloudRedirectError::Parse(format!("Invalid CloudRedirect master {}: {}", key, e))
        })
    }

    pub async fn fetch_app_stats(
        &self,
        account_id: &str,
        appid: &str,
    ) -> Option<CloudRedirectGameStats> {
        let clean_acc = validate_numeric_id(account_id, "account ID").ok()?;
        let clean_app = validate_numeric_id(appid, "AppID").ok()?;
        let key = format!("{}/{}/stats.json", clean_acc, clean_app);
        let bytes = self.get_object_optional(&key).await.ok().flatten()?;
        serde_json::from_slice(&bytes).ok()
    }
}

type CloudRedirectUnlockSummary = (u32, HashMap<String, Option<i64>>, Vec<(usize, Option<i64>)>);

/// Counts unique unlocked achievement bits + extracts unlock name -> timestamp map from CloudRedirect blocks.
pub fn extract_cloudredirect_unlocks(
    blocks: &[CloudRedirectAchBlock],
) -> CloudRedirectUnlockSummary {
    let mut unlocked_names: HashMap<String, Option<i64>> = HashMap::new();
    let mut unlocked_indices: Vec<(usize, Option<i64>)> = Vec::new();
    let mut total_bits = 0u32;

    for (block_idx, block) in blocks.iter().enumerate() {
        let block_offset = if block.stat_id > 0 {
            (block.stat_id as usize - 1) * 32
        } else {
            block_idx * 32
        };
        let mut block_count = 0u32;
        for bit_idx in 0..32usize {
            let bit_set = ((block.bits >> bit_idx) & 1) == 1;
            let unlock_ts = block
                .unlock_times
                .get(bit_idx)
                .copied()
                .filter(|&t| t > 0)
                .map(|t| t as i64);

            if bit_set || unlock_ts.is_some() {
                block_count += 1;
                unlocked_indices.push((block_offset + bit_idx, unlock_ts));
                if let Some(name) = block.names.get(bit_idx) {
                    let clean = name.trim();
                    if !clean.is_empty() {
                        unlocked_names
                            .entry(clean.to_ascii_lowercase())
                            .or_insert(unlock_ts);
                    }
                }
            }
        }
        total_bits = total_bits.saturating_add(block_count.max(block.bits.count_ones()));
    }

    (total_bits, unlocked_names, unlocked_indices)
}

#[derive(Debug, Deserialize)]
struct StoreAppDetailsWrapper {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    data: Option<StoreAppDetailsData>,
}

#[derive(Debug, Deserialize)]
struct StoreAppDetailsData {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    header_image: Option<String>,
}

async fn resolve_missing_app_info(
    http: &reqwest::Client,
    steam_client: Option<&SteamClient>,
    steam_api_key: Option<&str>,
    store_base_url: &str,
    appid_num: u64,
    appid_str: &str,
    fetch_store_details: bool,
) -> ResolvedAppInfo {
    let mut name: Option<String> = None;
    let mut cover_url: Option<String> = None;
    let mut trophies: Vec<SavedTrophy> = Vec::new();

    if let (Some(client), Some(key)) = (steam_client, steam_api_key.filter(|k| !k.trim().is_empty()))
    {
        if let Ok(schema) = client.fetch_game_schema(key, appid_num).await {
            if !schema.is_empty() {
                trophies = build_trophies_from_steam(&schema, &[]);
            }
        }
    }

    if fetch_store_details {
        let store_url = format!(
            "{}/api/appdetails?appids={}&l=english",
            store_base_url.trim_end_matches('/'),
            appid_str
        );
        if let Ok(resp) = http.get(&store_url).send().await {
            if resp.status().is_success() {
                if let Ok(map) = resp.json::<HashMap<String, StoreAppDetailsWrapper>>().await {
                    if let Some(wrapper) = map.get(appid_str) {
                        if wrapper.success {
                            if let Some(data) = &wrapper.data {
                                name = data
                                    .name
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                cover_url = data
                                    .header_image
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                            }
                        }
                    }
                }
            }
        }
    }

    ResolvedAppInfo {
        name: name.unwrap_or_else(|| format!("Steam App {}", appid_str)),
        cover_url,
        trophies,
    }
}

fn apply_cloudredirect_unlocks(
    trophies: &mut [SavedTrophy],
    unlocked_names: &HashMap<String, Option<i64>>,
    unlocked_indices: &[(usize, Option<i64>)],
) {
    if trophies.is_empty() || (unlocked_names.is_empty() && unlocked_indices.is_empty()) {
        return;
    }
    let index_map: HashMap<usize, Option<i64>> = unlocked_indices.iter().copied().collect();
    for (idx, t) in trophies.iter_mut().enumerate() {
        if t.unlocked {
            continue;
        }
        let matched_time = unlocked_names
            .get(&t.name.trim().to_ascii_lowercase())
            .or_else(|| unlocked_names.get(&t.id.trim().to_ascii_lowercase()))
            .copied()
            .or_else(|| index_map.get(&idx).copied());
        if let Some(ts) = matched_time {
            t.unlocked = true;
            if t.unlocked_time.is_none() {
                t.unlocked_time = ts;
            }
        }
    }
}

fn build_fallback_trophies_from_blocks(blocks: &[CloudRedirectAchBlock]) -> Vec<SavedTrophy> {
    let mut out = Vec::new();
    for block in blocks {
        for (bit_idx, raw_name) in block.names.iter().enumerate() {
            let name = raw_name.trim();
            if name.is_empty() {
                continue;
            }
            let unlock_ts = block
                .unlock_times
                .get(bit_idx)
                .copied()
                .filter(|&t| t > 0)
                .map(|t| t as i64);
            let unlocked = ((block.bits >> bit_idx) & 1) == 1 || unlock_ts.is_some();
            if !unlocked {
                continue;
            }
            out.push(SavedTrophy {
                id: name.to_string(),
                name: name.to_string(),
                description: String::new(),
                grade: String::new(),
                unlocked: true,
                unlocked_time: unlock_ts,
            });
        }
    }
    out
}

/// Applies CloudRedirect playtime, `last_played`, and unlocked achievement telemetry onto `db`.
pub fn merge_cloudredirect_entry(
    db: &mut LibraryDatabase,
    appid_str: &str,
    master: &CloudRedirectMasterEntry,
    per_game: Option<&CloudRedirectGameStats>,
    resolved: Option<&ResolvedAppInfo>,
    now: u64,
) -> bool {
    let blocks = per_game
        .filter(|g| !g.achievements.is_empty())
        .map(|g| g.achievements.as_slice())
        .unwrap_or(&master.achievements);

    let (cr_unlocked, unlocked_names, unlocked_indices) = extract_cloudredirect_unlocks(blocks);
    let incoming_playtime = master.playtime.minutes_forever;
    let incoming_last_played = (master.playtime.last_played > 0).then_some(master.playtime.last_played);

    if let Some(existing) = db.games.get_mut(appid_str) {
        if incoming_playtime == 0 && incoming_last_played.is_none() && cr_unlocked == 0 {
            return false;
        }

        existing.playtime_minutes = existing
            .playtime_minutes
            .max(incoming_playtime)
            .max(existing.base_playtime_minutes);
        existing.last_played = match (incoming_last_played, existing.last_played.filter(|&t| t > 0))
        {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, b) => b,
        };

        if existing.cover_url.is_none() {
            if let Some(info) = resolved {
                if info.cover_url.is_some() {
                    existing.cover_url = info.cover_url.clone();
                }
            }
        }

        // Backfill missing manifest from Steam GetSchemaForGame (or CloudRedirect names fallback)
        if existing.trophies.is_empty() {
            if let Some(info) = resolved {
                if !info.trophies.is_empty() {
                    existing.trophies = info.trophies.clone();
                }
            }
            if existing.trophies.is_empty() && existing.total == 0 {
                let fallback = build_fallback_trophies_from_blocks(blocks);
                if !fallback.is_empty() {
                    existing.trophies = fallback;
                }
            }
        }

        // Union unlocked achievements monotonically by name or bit index
        if !existing.trophies.is_empty() {
            apply_cloudredirect_unlocks(&mut existing.trophies, &unlocked_names, &unlocked_indices);
            let total = existing.total.max(existing.trophies.len() as u32);
            let unlocked = existing
                .unlocked
                .max(existing.trophies.iter().filter(|t| t.unlocked).count() as u32)
                .min(total);
            existing.total = total;
            existing.unlocked = unlocked;
            existing.pct = (unlocked * 100).checked_div(total).unwrap_or(0);
            existing.platinum = total > 0 && unlocked == total;
        } else if existing.total > 0 && cr_unlocked > existing.unlocked {
            let clamped = cr_unlocked.min(existing.total);
            existing.unlocked = clamped;
            existing.pct = ((clamped as u64 * 100) / existing.total as u64).min(100) as u32;
            existing.platinum = clamped >= existing.total;
        }

        existing.last_scanned = now;
        return true;
    }

    // Do not create new rows from empty unplayed stubs inside 0/stats.json
    if incoming_playtime == 0 && incoming_last_played.is_none() && cr_unlocked == 0 {
        return false;
    }

    let info = resolved.cloned().unwrap_or(ResolvedAppInfo {
        name: format!("Steam App {}", appid_str),
        cover_url: None,
        trophies: Vec::new(),
    });

    let mut trophies = info.trophies;
    if trophies.is_empty() {
        trophies = build_fallback_trophies_from_blocks(blocks);
    }
    apply_cloudredirect_unlocks(&mut trophies, &unlocked_names, &unlocked_indices);

    let total = if !trophies.is_empty() {
        trophies.len() as u32
    } else {
        cr_unlocked
    };
    let unlocked = if !trophies.is_empty() {
        trophies.iter().filter(|t| t.unlocked).count() as u32
    } else {
        cr_unlocked
    };
    let pct = (unlocked * 100).checked_div(total).unwrap_or(0);
    let platinum = total > 0 && !trophies.is_empty() && unlocked == total;

    db.games.insert(
        appid_str.to_string(),
        SavedGameEntry {
            id: appid_str.to_string(),
            name: info.name,
            platform: "Steam".to_string(),
            appid: Some(appid_str.to_string()),
            unlocked,
            total,
            pct,
            platinum,
            base_playtime_minutes: 0,
            playtime_minutes: incoming_playtime,
            last_played: incoming_last_played,
            source: "cloudredirect".to_string(),
            last_scanned: now,
            cover_url: info.cover_url,
            trophies,
        },
    );

    true
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudRedirectSyncReport {
    pub apps_in_master: usize,
    pub games_merged: usize,
    pub total_games_in_db: usize,
    pub synced_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CloudRedirectSyncOutcome {
    Started {
        cooldown_secs: u64,
    },
    Completed(CloudRedirectSyncReport),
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

/// Runs CloudRedirect RustFS sync for `user_id`, merges monotonically into user's library, and notifies SSE.
pub async fn run_cloudredirect_sync(
    state: SharedState,
    user_id: i64,
    force: bool,
) -> CloudRedirectSyncOutcome {
    let (
        endpoint,
        bucket,
        account_id,
        access_key,
        secret_key,
        steam_api_key,
        steam_api_base,
        store_base,
        cooldown_secs,
        cooldown_remaining,
        sync_flag,
        sync_lock,
        allow_lan_s3,
    ) = {
        let guard = state.read().await;
        let allow_lan = guard.user_allows_lan_s3(user_id);
        let Some(vault) = guard.vault(user_id) else {
            return CloudRedirectSyncOutcome::NotConfigured {
                message: "User account not found".to_string(),
            };
        };
        let now = current_timestamp();
        let remaining = vault.cloudredirect_cooldown_remaining_secs(now);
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
            vault
                .settings
                .cloudredirect_s3_access_key
                .clone()
                .unwrap_or_default(),
            vault
                .settings
                .cloudredirect_s3_secret_key
                .clone()
                .unwrap_or_default(),
            vault.settings.steam_api_key.clone(),
            vault.settings.steam_api_base_url.clone(),
            vault.settings.steam_store_base_url.clone(),
            vault.settings.steam_sync_cooldown_secs,
            remaining,
            Arc::clone(&vault.cloudredirect_sync_in_progress),
            Arc::clone(&vault.cloudredirect_sync_lock),
            allow_lan,
        )
    };

    if endpoint.trim().is_empty()
        || bucket.trim().is_empty()
        || account_id.trim().is_empty()
        || access_key.trim().is_empty()
        || secret_key.trim().is_empty()
    {
        return CloudRedirectSyncOutcome::NotConfigured {
            message: "CloudRedirect RustFS endpoint, bucket, account ID, or credentials are not configured".to_string(),
        };
    }

    if let Err(reason) = crate::security::validate_s3_endpoint_with_policy(&endpoint, allow_lan_s3) {
        record_cloudredirect_sync_failure(&state, user_id, &reason).await;
        return CloudRedirectSyncOutcome::Failed { message: reason };
    }

    if !force && cooldown_remaining > 0 {
        let last_sync_at = state
            .read()
            .await
            .vault(user_id)
            .and_then(|v| v.last_cloudredirect_sync_at);
        return CloudRedirectSyncOutcome::Cooldown {
            cooldown_remaining_secs: cooldown_remaining,
            cooldown_secs,
            last_sync_at,
        };
    }

    if sync_flag
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return CloudRedirectSyncOutcome::InProgress;
    }
    let _in_progress_guard = SyncInProgressGuard(sync_flag);
    let _sync_mutex_guard = sync_lock.lock().await;

    if !force {
        let guard = state.read().await;
        if let Some(vault) = guard.vault(user_id) {
            let now = current_timestamp();
            let remaining = vault.cloudredirect_cooldown_remaining_secs(now);
            if remaining > 0 {
                return CloudRedirectSyncOutcome::Cooldown {
                    cooldown_remaining_secs: remaining,
                    cooldown_secs,
                    last_sync_at: vault.last_cloudredirect_sync_at,
                };
            }
        }
    }

    let s3 = match CloudRedirectS3Client::new(&endpoint, &bucket, &access_key, &secret_key) {
        Ok(c) => c,
        Err(e) => {
            let msg = e.to_string();
            record_cloudredirect_sync_failure(&state, user_id, &msg).await;
            return CloudRedirectSyncOutcome::Failed { message: msg };
        }
    };

    let master_map = match s3.fetch_master_stats(&account_id).await {
        Ok(m) => m,
        Err(e) => {
            let msg = e.to_string();
            tracing::error!("CloudRedirect master stats fetch failed: {}", msg);
            record_cloudredirect_sync_failure(&state, user_id, &msg).await;
            return CloudRedirectSyncOutcome::Failed { message: msg };
        }
    };

    let (existing_ids, needs_trophies_ids): (HashSet<String>, HashSet<String>) = {
        let guard = state.read().await;
        let Some(vault) = guard.vault(user_id) else {
            return CloudRedirectSyncOutcome::Failed {
                message: "User account was removed during sync".to_string(),
            };
        };
        let all_ids = vault.database.games.keys().cloned().collect();
        let empty_trophies = vault
            .database
            .games
            .iter()
            .filter(|(_, g)| g.trophies.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        (all_ids, empty_trophies)
    };

    let steam_client = SteamClient::new(steam_api_base).ok();
    let store_http = match reqwest::Client::builder()
        .timeout(Duration::from_secs(S3_REQUEST_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("TrophyVault/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            let msg = scrub_url_secrets(&format!("HTTP client initialization failed: {}", e.without_url()));
            record_cloudredirect_sync_failure(&state, user_id, &msg).await;
            return CloudRedirectSyncOutcome::Failed { message: msg };
        }
    };
    let store_base = if store_base.trim().is_empty() {
        DEFAULT_STORE_API_BASE.to_string()
    } else {
        store_base
    };

    let sem = Arc::new(Semaphore::new(CLOUDREDIRECT_CONCURRENCY));
    let mut active_keys: Vec<(String, CloudRedirectMasterEntry)> = master_map
        .into_iter()
        .filter(|(appid, entry)| {
            if !appid.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            let (bits, _, _) = extract_cloudredirect_unlocks(&entry.achievements);
            entry.playtime.minutes_forever > 0 || entry.playtime.last_played > 0 || bits > 0
        })
        .collect();
    active_keys.sort_by(|a, b| a.0.cmp(&b.0));

    let mut handles = Vec::with_capacity(active_keys.len());
    for (appid_str, entry) in active_keys {
        let permit_sem = Arc::clone(&sem);
        let s3_c = s3.clone();
        let acc_c = account_id.clone();
        let in_db = existing_ids.contains(&appid_str);
        let needs_trophies = !in_db || needs_trophies_ids.contains(&appid_str);
        let needs_per_game = !entry.achievements.is_empty();
        let steam_c = steam_client.clone();
        let steam_k = steam_api_key.clone();
        let store_http_c = store_http.clone();
        let store_base_c = store_base.clone();

        handles.push(tokio::spawn(async move {
            let _permit = permit_sem.acquire().await.ok();
            let per_game = if needs_per_game {
                s3_c.fetch_app_stats(&acc_c, &appid_str).await
            } else {
                None
            };
            let resolved = if needs_trophies {
                if let Ok(appid_num) = appid_str.parse::<u64>() {
                    Some(
                        resolve_missing_app_info(
                            &store_http_c,
                            steam_c.as_ref(),
                            steam_k.as_deref(),
                            &store_base_c,
                            appid_num,
                            &appid_str,
                            !in_db,
                        )
                        .await,
                    )
                } else {
                    None
                }
            } else {
                None
            };
            (appid_str, entry, per_game, resolved)
        }));
    }

    let now = current_timestamp();
    let apps_in_master = handles.len();
    let mut games_merged = 0usize;

    let mut results = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(item) = h.await {
            results.push(item);
        }
    }

    let mut db_to_save = {
        let guard = state.read().await;
        let Some(vault) = guard.vault(user_id) else {
            return CloudRedirectSyncOutcome::Failed {
                message: "User account was removed during sync".to_string(),
            };
        };
        vault.database.clone()
    };

    for (appid_str, entry, per_game, resolved) in &results {
        if merge_cloudredirect_entry(
            &mut db_to_save,
            appid_str,
            entry,
            per_game.as_ref(),
            resolved.as_ref(),
            now,
        ) {
            games_merged += 1;
        }
    }

    db_to_save.last_updated = now;
    let total_games_in_db = db_to_save.games.len();

    {
        let guard = state.read().await;
        if let Err(e) = guard.save_user_db_atomic(user_id, &db_to_save) {
            let msg = format!(
                "Failed to save synced CloudRedirect database to SQLite: {}",
                e
            );
            tracing::error!("{}", msg);
            drop(guard);
            record_cloudredirect_sync_failure(&state, user_id, &msg).await;
            return CloudRedirectSyncOutcome::Failed { message: msg };
        }
    }

    let summary_msg = format!(
        "Synced {} CloudRedirect entries (from {} active AppIDs)",
        games_merged, apps_in_master
    );

    {
        let mut write_guard = state.write().await;
        let conn_arc = Arc::clone(&write_guard.conn);
        if let Some(vault) = write_guard.vault_mut(user_id) {
            vault.database = db_to_save;
            vault.last_modified = std::time::SystemTime::now();
            vault.last_cloudredirect_sync_at = Some(now);
            vault.last_cloudredirect_sync_status = Some("ok".to_string());
            vault.last_cloudredirect_sync_message = Some(summary_msg.clone());
            if let Err(e) = vault.persist_cloudredirect_sync_metadata(&conn_arc) {
                tracing::warn!("Failed to persist CloudRedirect sync metadata: {}", e);
            }
        }
        write_guard.broadcast_update(user_id);
    }

    tracing::info!("{}", summary_msg);

    CloudRedirectSyncOutcome::Completed(CloudRedirectSyncReport {
        apps_in_master,
        games_merged,
        total_games_in_db,
        synced_at: now,
    })
}

async fn record_cloudredirect_sync_failure(state: &SharedState, user_id: i64, message: &str) {
    let scrubbed = scrub_url_secrets(message);
    let mut write_guard = state.write().await;
    let conn_arc = Arc::clone(&write_guard.conn);
    if let Some(vault) = write_guard.vault_mut(user_id) {
        vault.last_cloudredirect_sync_status = Some("error".to_string());
        vault.last_cloudredirect_sync_message = Some(scrubbed);
        let _ = vault.persist_cloudredirect_sync_metadata(&conn_arc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use trophyvault_core::storage::DatabasePreferences;

    #[test]
    fn test_sigv4_headers_format() {
        let client = CloudRedirectS3Client::new(
            "http://192.168.0.100:9000",
            "cloudredirect",
            "test-ak",
            "test-sk",
        )
        .unwrap();
        let ts = chrono::DateTime::parse_from_rfc3339("2026-12-11T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (url, headers) = client
            .build_signed_get_headers("462943940/0/stats.json", ts)
            .unwrap();
        assert_eq!(
            url,
            "http://192.168.0.100:9000/cloudredirect/462943940/0/stats.json"
        );
        let auth = headers.get(AUTHORIZATION).unwrap().to_str().unwrap();
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=test-ak/20261211/us-east-1/s3/aws4_request"));
        assert!(auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
    }

    #[test]
    fn test_merge_cloudredirect_monotonic_and_unlock_union() {
        let mut db = LibraryDatabase {
            version: 1,
            last_updated: 1000,
            preferences: DatabasePreferences::default(),
            manual_games: Vec::new(),
            games: HashMap::new(),
        };

        db.games.insert(
            "1030300".to_string(),
            SavedGameEntry {
                id: "1030300".to_string(),
                name: "Hollow Knight: Silksong".to_string(),
                platform: "Steam".to_string(),
                appid: Some("1030300".to_string()),
                unlocked: 1,
                total: 2,
                pct: 50,
                platinum: false,
                base_playtime_minutes: 0,
                playtime_minutes: 300,
                last_played: Some(1750000000),
                source: "steam".to_string(),
                last_scanned: 1750000000,
                cover_url: None,
                trophies: vec![
                    SavedTrophy {
                        id: "ach0".to_string(),
                        name: "Equipped".to_string(),
                        description: "".to_string(),
                        grade: "".to_string(),
                        unlocked: true,
                        unlocked_time: Some(1750000000),
                    },
                    SavedTrophy {
                        id: "ach1".to_string(),
                        name: "Arsenal".to_string(),
                        description: "".to_string(),
                        grade: "".to_string(),
                        unlocked: false,
                        unlocked_time: None,
                    },
                ],
            },
        );

        let master_existing: CloudRedirectMasterEntry = serde_json::from_str(
            r#"{"playtime":{"minutes_forever":420,"last_played":1760000000},"achievements":[{"stat_id":1,"bits":4,"unlock_times":[0,0,1759000000]}]}"#,
        )
        .unwrap();
        let per_game: CloudRedirectGameStats = serde_json::from_str(
            r#"{"achievements":[{"stat_id":1,"bits":4,"unlock_times":[0,0,1759000000],"names":["Equipped","","Arsenal"]}]}"#,
        )
        .unwrap();

        assert!(merge_cloudredirect_entry(
            &mut db,
            "1030300",
            &master_existing,
            Some(&per_game),
            None,
            1760000100
        ));

        let g = db.games.get("1030300").unwrap();
        assert_eq!(g.playtime_minutes, 420);
        assert_eq!(g.last_played, Some(1760000000));
        assert_eq!(g.unlocked, 2);
        assert_eq!(g.pct, 100);
        assert!(g.platinum);

        // Empty 0-minute stub should not create a game
        let empty_stub = CloudRedirectMasterEntry::default();
        assert!(!merge_cloudredirect_entry(
            &mut db,
            "999999",
            &empty_stub,
            None,
            None,
            1760000100
        ));
        assert!(!db.games.contains_key("999999"));

        // Missing Family-shared AppID gets inserted cleanly
        let shared: CloudRedirectMasterEntry = serde_json::from_str(
            r#"{"playtime":{"minutes_forever":1689,"last_played":1765000000},"achievements":[]}"#,
        )
        .unwrap();
        let info = ResolvedAppInfo {
            name: "DOOM: The Dark Ages".to_string(),
            cover_url: Some("https://cdn.example.com/doom.jpg".to_string()),
            trophies: Vec::new(),
        };
        assert!(merge_cloudredirect_entry(
            &mut db,
            "3017860",
            &shared,
            None,
            Some(&info),
            1765000100
        ));
        let doom = db.games.get("3017860").unwrap();
        assert_eq!(doom.name, "DOOM: The Dark Ages");
        assert_eq!(doom.source, "cloudredirect");
        assert_eq!(doom.playtime_minutes, 1689);
    }
}
