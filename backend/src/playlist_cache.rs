use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};
use tracing::{error, info, warn};
use url::Url;

use crate::{
    db::Database,
    proxy::{
        add_security_headers, fetch_stream_with_referer,
        fetch_upstream_title_hls_for_season_episode_server, is_cdn_segment, is_valid_remote_url,
        normalize_upstream_hls_url, read_body_with_cap, resolve_relative_url, urlencoding,
        MAX_PLAYLIST_BYTES,
    },
    AppState,
};

static URI_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"URI="([^"]+)""#).expect("valid URI regex"));
static EXPIRES_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:^|[?&;,=\"'\s])(?:x-expires|expires)=([0-9]{1,13})"#)
        .expect("valid expires regex")
});

const MAX_EAGER_CHILD_PLAYLISTS: usize = 16;
const MAX_STORED_CHILD_PLAYLISTS: usize = 256;
const SUB_PLAYLIST_CONCURRENCY: usize = 6;
const REFRESH_COOLDOWN_SECS: u64 = 60;
const MAX_REFRESH_COOLDOWN_KEYS: usize = 2048;
const MAX_MEMORY_CACHE_ENTRIES: usize = 512;
const MAX_MEMORY_CACHE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Deserialize, Default, Clone)]
pub struct StreamParams {
    #[serde(default)]
    pub refresh: Option<String>,
    #[serde(default)]
    pub ep: Option<i32>,
    #[serde(default)]
    pub season: Option<i32>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub server: Option<usize>,
}

impl StreamParams {
    pub fn is_refresh(&self) -> bool {
        self.refresh
            .as_deref()
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    }
}

pub fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '.')
}

pub fn extract_filename(uri: &str) -> String {
    let clean = uri.split('?').next().unwrap_or(uri);
    clean.rsplit('/').next().unwrap_or(clean).to_string()
}

fn strip_numeric_suffix<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let idx = input.rfind(prefix)?;
    let digits = &input[idx + prefix.len()..];
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        Some(&input[..idx])
    } else {
        None
    }
}

/// Extract the canonical movie slug from a playlist cache directory name
/// (e.g. `friends_s2_ep25_srv2` -> `friends`, `interstellar` -> `interstellar`).
pub fn extract_base_slug_from_cache_dir(dir_name: &str) -> &str {
    let mut base = dir_name;
    if let Some(stripped) = strip_numeric_suffix(base, "_srv") {
        base = stripped;
    }
    if let Some(stripped) = strip_numeric_suffix(base, "_ep") {
        base = stripped;
    }
    if let Some(stripped) = strip_numeric_suffix(base, "_s") {
        base = stripped;
    }
    base
}

pub fn slug_matches_cache_dir_name(dir_name: &str, slug: &str) -> bool {
    extract_base_slug_from_cache_dir(dir_name) == slug
}

/// Collect all movie slugs that currently have a cached `master.m3u8` on disk.
pub fn cached_slugs_set(base_dir: &Path) -> HashSet<String> {
    let mut slugs = HashSet::new();
    let Ok(entries) = std::fs::read_dir(base_dir) else {
        return slugs;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.join("master.m3u8").is_file() {
            let dir_name = entry.file_name();
            let dir_str = dir_name.to_string_lossy();
            slugs.insert(extract_base_slug_from_cache_dir(&dir_str).to_string());
        }
    }
    slugs
}

pub const MAX_CACHE_AGE_SECS: u64 = 4 * 3600;

pub fn extract_expiration_timestamp(content: &str, stream_url: &str) -> Option<u64> {
    fn decode_once(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut output = Vec::with_capacity(bytes.len());
        let mut index = 0;
        while index < bytes.len() {
            if bytes[index] == b'%' && index + 2 < bytes.len() {
                let digit = |byte: u8| (byte as char).to_digit(16).map(|value| value as u8);
                if let (Some(high), Some(low)) =
                    (digit(bytes[index + 1]), digit(bytes[index + 2]))
                {
                    output.push((high << 4) | low);
                    index += 3;
                    continue;
                }
            }
            output.push(bytes[index]);
            index += 1;
        }
        String::from_utf8_lossy(&output).into_owned()
    }

    let mut text = format!("{stream_url}\n{content}");
    let mut earliest = None;
    for _ in 0..3 {
        for captures in EXPIRES_REGEX.captures_iter(&text) {
            if let Ok(timestamp) = captures[1].parse::<u64>() {
                earliest =
                    Some(earliest.map_or(timestamp, |current: u64| current.min(timestamp)));
            }
        }
        let decoded = decode_once(&text);
        if decoded == text {
            break;
        }
        text = decoded;
    }
    earliest
}

#[derive(Debug)]
struct MemoryCacheEntry {
    content: String,
    expires_at_epoch: u64,
    inserted_at: Instant,
    last_access_seq: AtomicU64,
    bytes: usize,
}

#[derive(Debug, Default)]
struct MemoryPlaylistStore {
    entries: HashMap<String, MemoryCacheEntry>,
    total_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct PlaylistCache {
    base_dir: PathBuf,
    cache: Arc<RwLock<MemoryPlaylistStore>>,
    access_counter: Arc<AtomicU64>,
    refresh_cooldowns: Arc<Mutex<HashMap<String, Instant>>>,
    inflight_crawls: Arc<tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Notify>>>>,
}

pub type PlaylistCacheService = PlaylistCache;

impl Default for PlaylistCache {
    fn default() -> Self {
        let path = std::env::var("PLAYLISTS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("data/playlists"));
        Self::new(path)
    }
}

fn current_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn memory_cache_key(
    slug: &str,
    ep: Option<i32>,
    season: Option<i32>,
    server: Option<usize>,
    file: &str,
) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        slug,
        season.unwrap_or(1),
        ep.unwrap_or(1),
        server.unwrap_or(0),
        file
    )
}

impl PlaylistCache {
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
            cache: Arc::new(RwLock::new(MemoryPlaylistStore::default())),
            access_counter: Arc::new(AtomicU64::new(1)),
            refresh_cooldowns: Arc::new(Mutex::new(HashMap::new())),
            inflight_crawls: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
        }
    }

    pub fn get_memory(&self, key: &str) -> Option<String> {
        self.get_memory_with_expiry(key).map(|(v, _)| v)
    }

    fn get_memory_with_expiry(&self, key: &str) -> Option<(String, u64)> {
        let now_epoch = current_epoch_secs();
        let expired = {
            let guard = self.cache.read().unwrap_or_else(|e| e.into_inner());
            let entry = guard.entries.get(key)?;
            if entry.expires_at_epoch <= now_epoch {
                true
            } else {
                let seq = self.access_counter.fetch_add(1, Ordering::Relaxed);
                entry.last_access_seq.store(seq, Ordering::Relaxed);
                return Some((entry.content.clone(), entry.expires_at_epoch));
            }
        };

        if expired {
            let mut write_guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = write_guard.entries.get(key) {
                if entry.expires_at_epoch <= now_epoch {
                    if let Some(removed) = write_guard.entries.remove(key) {
                        write_guard.total_bytes =
                            write_guard.total_bytes.saturating_sub(removed.bytes);
                    }
                }
            }
        }
        None
    }

    pub fn set_memory(&self, key: String, value: String) {
        let expires_at_epoch = current_epoch_secs().saturating_add(MAX_CACHE_AGE_SECS);
        self.set_memory_with_expiry(key, value, expires_at_epoch);
    }

    pub fn set_memory_with_expiry(&self, key: String, value: String, expires_at_epoch: u64) {
        let bytes = key.len().saturating_add(value.len());
        if bytes > MAX_MEMORY_CACHE_BYTES {
            return;
        }
        let now = Instant::now();
        let now_epoch = current_epoch_secs();
        if expires_at_epoch <= now_epoch {
            return;
        }

        let seq = self.access_counter.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.entries.remove(&key) {
            guard.total_bytes = guard.total_bytes.saturating_sub(existing.bytes);
        }

        while (!guard.entries.is_empty())
            && (guard.entries.len() >= MAX_MEMORY_CACHE_ENTRIES
                || guard.total_bytes.saturating_add(bytes) > MAX_MEMORY_CACHE_BYTES)
        {
            if let Some(lru_key) = guard
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_access_seq.load(Ordering::Relaxed))
                .map(|(k, _)| k.clone())
            {
                if let Some(evicted) = guard.entries.remove(&lru_key) {
                    guard.total_bytes = guard.total_bytes.saturating_sub(evicted.bytes);
                }
            } else {
                break;
            }
        }

        guard.total_bytes = guard.total_bytes.saturating_add(bytes);
        guard.entries.insert(
            key,
            MemoryCacheEntry {
                content: value,
                expires_at_epoch,
                inserted_at: now,
                last_access_seq: AtomicU64::new(seq),
                bytes,
            },
        );
    }

    pub fn clear_memory_slug(&self, slug: &str) {
        let prefix = format!("{}|", slug);
        let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        let keys_to_remove: Vec<String> = guard
            .entries
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        for k in keys_to_remove {
            if let Some(removed) = guard.entries.remove(&k) {
                guard.total_bytes = guard.total_bytes.saturating_sub(removed.bytes);
            }
        }
    }

    pub fn clear_memory_all(&self) {
        let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        guard.entries.clear();
        guard.total_bytes = 0;
    }

    pub fn memory_cache_stats(&self) -> (usize, usize) {
        let guard = self.cache.read().unwrap_or_else(|e| e.into_inner());
        (guard.entries.len(), guard.total_bytes)
    }

    pub fn prune_memory_cache(&self, max_age: Duration) {
        let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let now_epoch = current_epoch_secs();
        let mut freed = 0usize;
        guard.entries.retain(|_, entry| {
            let keep = entry.expires_at_epoch > now_epoch
                && now.duration_since(entry.inserted_at) < max_age;
            if !keep {
                freed = freed.saturating_add(entry.bytes);
            }
            keep
        });
        guard.total_bytes = guard.total_bytes.saturating_sub(freed);
    }

    fn allow_forced_refresh(&self, refresh_key: &str) -> bool {
        let mut guard = self
            .refresh_cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        guard.retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(REFRESH_COOLDOWN_SECS));
        if guard.contains_key(refresh_key) {
            return false;
        }
        if guard.len() >= MAX_REFRESH_COOLDOWN_KEYS {
            guard.clear();
        }
        guard.insert(refresh_key.to_string(), now);
        true
    }

    /// Scan `base_dir` on a blocking thread and delete expired playlist cache directories,
    /// also evicting their slugs from the in-memory RAM cache.
    pub async fn cleanup_expired_disk_cache(&self) -> usize {
        let base_dir = self.base_dir.clone();
        let removed_slugs =
            tokio::task::spawn_blocking(move || cleanup_expired_dirs_sync(&base_dir))
                .await
                .unwrap_or_default();
        for slug in &removed_slugs {
            self.clear_memory_slug(slug);
        }
        removed_slugs.len()
    }

    pub fn start_cleanup_task(&self, db: Database) {
        let service = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(3600));
            loop {
                interval.tick().await;
                let cleanup_db = db.clone();
                match db
                    .run_blocking(move || cleanup_db.cleanup_expired_playlist_cache())
                    .await
                {
                    Ok(deleted) => {
                        if deleted > 0 {
                            info!(
                                "🧹 Purged {} expired playlist cache entries from SQLite",
                                deleted
                            );
                        }
                    }
                    Err(e) => {
                        warn!("Failed to cleanup expired playlist cache from SQLite: {}", e);
                    }
                }
                let removed_dirs = service.cleanup_expired_disk_cache().await;
                if removed_dirs > 0 {
                    info!(
                        "🧹 Purged {} expired playlist cache directories from disk",
                        removed_dirs
                    );
                }
                service.prune_memory_cache(Duration::from_secs(MAX_CACHE_AGE_SECS));
            }
        });
    }

    pub fn base_dir(&self) -> PathBuf {
        self.base_dir.clone()
    }

    pub fn cache_slug_dir_with_season_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
    ) -> PathBuf {
        let srv_suffix = match server {
            Some(s) if s > 0 => format!("_srv{}", s),
            _ => String::new(),
        };
        match (season, ep) {
            (Some(s), Some(e)) if s > 1 => self
                .base_dir
                .join(format!("{}_s{}_ep{}{}", slug, s, e, srv_suffix)),
            (Some(s), None) if s > 1 => self
                .base_dir
                .join(format!("{}_s{}_ep1{}", slug, s, srv_suffix)),
            (_, Some(e)) if e > 1 => self
                .base_dir
                .join(format!("{}_ep{}{}", slug, e, srv_suffix)),
            _ => {
                if srv_suffix.is_empty() {
                    self.base_dir.join(slug)
                } else {
                    self.base_dir.join(format!("{}{}", slug, srv_suffix))
                }
            }
        }
    }

    pub fn cache_slug_dir_with_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        server: Option<usize>,
    ) -> PathBuf {
        self.cache_slug_dir_with_season_server(slug, ep, None, server)
    }

    pub fn cache_slug_dir(&self, slug: &str, ep: Option<i32>) -> PathBuf {
        self.cache_slug_dir_with_server(slug, ep, None)
    }

    pub fn slug_dir(&self, slug: &str) -> PathBuf {
        self.cache_slug_dir_with_server(slug, None, None)
    }

    pub fn master_path(&self, slug: &str) -> PathBuf {
        self.master_path_for_ep_server(slug, None, None)
    }

    pub fn master_path_for_ep(&self, slug: &str, ep: Option<i32>) -> PathBuf {
        self.master_path_for_ep_server(slug, ep, None)
    }

    pub fn master_path_for_ep_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        server: Option<usize>,
    ) -> PathBuf {
        self.cache_slug_dir_with_server(slug, ep, server)
            .join("master.m3u8")
    }

    pub fn master_path_for_season_ep_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
    ) -> PathBuf {
        self.cache_slug_dir_with_season_server(slug, ep, season, server)
            .join("master.m3u8")
    }

    pub fn file_path(&self, slug: &str, file: &str) -> PathBuf {
        self.file_path_for_ep_server(slug, None, None, file)
    }

    pub fn file_path_for_ep(&self, slug: &str, ep: Option<i32>, file: &str) -> PathBuf {
        self.file_path_for_ep_server(slug, ep, None, file)
    }

    pub fn file_path_for_ep_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        server: Option<usize>,
        file: &str,
    ) -> PathBuf {
        self.cache_slug_dir_with_server(slug, ep, server).join(file)
    }

    pub fn file_path_for_season_ep_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        file: &str,
    ) -> PathBuf {
        self.cache_slug_dir_with_season_server(slug, ep, season, server)
            .join(file)
    }

    pub fn cache_count(&self) -> usize {
        std::fs::read_dir(&self.base_dir)
            .map(|entries| entries.filter_map(Result::ok).count())
            .unwrap_or(0)
    }

    /// Delete all cached playlist directories belonging to `slug` (`{slug}`, `{slug}_ep*`, `{slug}_s*`, `{slug}_srv*`).
    pub async fn clear_slug_all(&self, slug: &str) -> std::io::Result<usize> {
        self.clear_memory_slug(slug);
        let base_dir = self.base_dir.clone();
        let slug_owned = slug.to_string();
        tokio::task::spawn_blocking(move || {
            if !base_dir.exists() {
                return Ok(0);
            }
            let mut removed = 0usize;
            for entry in std::fs::read_dir(&base_dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.is_dir() {
                    let name = entry.file_name();
                    if slug_matches_cache_dir_name(&name.to_string_lossy(), &slug_owned) {
                        std::fs::remove_dir_all(&path)?;
                        removed += 1;
                    }
                }
            }
            Ok(removed)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    pub async fn clear_all(&self) -> std::io::Result<usize> {
        self.clear_memory_all();
        let base_dir = self.base_dir.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<usize> {
            let mut count = 0;
            if base_dir.exists() {
                for entry in std::fs::read_dir(&base_dir)?.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        std::fs::remove_dir_all(&path)?;
                        count += 1;
                    } else if path.is_file() {
                        std::fs::remove_file(&path)?;
                    }
                }
            }
            Ok(count)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    pub async fn clear_slug(&self, slug: &str) -> std::io::Result<()> {
        let _ = self.clear_slug_all(slug).await?;
        Ok(())
    }

    pub async fn prewarm_hot_movies(&self, slugs: &[String], db: &Database) {
        if slugs.is_empty() {
            return;
        }
        info!(
            "🚀 [Prewarm] Starting zero-delay HLS prewarming for {} hot movies...",
            slugs.len()
        );
        let semaphore = Arc::new(tokio::sync::Semaphore::new(3));
        let mut join_set = tokio::task::JoinSet::new();

        for slug in slugs {
            let slug_clone = slug.clone();
            let cache = self.clone();
            let db_clone = db.clone();
            let sem = semaphore.clone();

            join_set.spawn(async move {
                let _permit = match sem.acquire_owned().await {
                    Ok(p) => p,
                    Err(_) => return,
                };
                info!("⚡ [Prewarm] Prewarming HLS playlist for '{}'...", slug_clone);
                let _ = cache.get_master(&slug_clone, false, Some(&db_clone)).await;
            });
        }

        while join_set.join_next().await.is_some() {}
        info!("✅ [Prewarm] Completed zero-delay HLS prewarming.");
    }

    pub async fn get_master(
        &self,
        slug: &str,
        refresh: bool,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_master_for_episode(slug, None, refresh, db).await
    }

    pub async fn get_master_for_episode(
        &self,
        slug: &str,
        ep: Option<i32>,
        refresh: bool,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_master_for_episode_server(slug, ep, None, refresh, db)
            .await
    }

    pub async fn get_master_for_episode_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        server: Option<usize>,
        refresh: bool,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_master_for_season_episode_server(slug, ep, None, server, refresh, db)
            .await
    }

    pub async fn get_master_for_season_episode_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        refresh: bool,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_master_for_season_episode_server_with_source(slug, ep, season, server, refresh, db)
            .await
            .map(|(content, _)| content)
    }

    async fn get_master_for_season_episode_server_with_source(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        refresh: bool,
        db: Option<&Database>,
    ) -> Result<(String, &'static str), (StatusCode, String)> {
        let master_file = self.master_path_for_season_ep_server(slug, ep, season, server);
        let slug_dir = self.cache_slug_dir_with_season_server(slug, ep, season, server);

        let effective_refresh = if refresh {
            let key = format!("{}:{:?}:{:?}:{:?}", slug, season, ep, server);
            if self.allow_forced_refresh(&key) {
                true
            } else {
                warn!("Debounced ?refresh=1 request for key '{}'", key);
                false
            }
        } else {
            false
        };

        let master_mem_key = memory_cache_key(slug, ep, season, server, "master.m3u8");
        if !effective_refresh {
            if let Some((cached_master, expires_at_epoch)) =
                self.get_memory_with_expiry(&master_mem_key)
            {
                self.warm_primary_variants_from_master(
                    slug,
                    ep,
                    season,
                    server,
                    &cached_master,
                    expires_at_epoch,
                );
                return Ok((cached_master, "ram_hit"));
            }
        } else {
            self.clear_memory_slug(slug);
        }

        if !effective_refresh && tokio::fs::try_exists(&master_file).await.unwrap_or(false) {
            let meta_path = slug_dir.join(".metadata.json");
            let mut is_expired = false;
            let mut resolved_expires_at: Option<u64> = None;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            if tokio::fs::try_exists(&meta_path).await.unwrap_or(false) {
                match tokio::fs::read_to_string(&meta_path).await {
                    Ok(meta_str) => match serde_json::from_str::<serde_json::Value>(&meta_str) {
                        Ok(meta_json) => {
                            let cached_at = match meta_json.get("cached_at").and_then(|v| v.as_u64()) {
                                Some(ts) => ts,
                                None => tokio::fs::metadata(&master_file)
                                    .await
                                    .ok()
                                    .and_then(|m| m.modified().ok())
                                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs())
                                    .unwrap_or(0),
                            };
                            if let Some(exp) = meta_json.get("expires_at").and_then(|v| v.as_u64())
                            {
                                let bounded_exp =
                                    exp.min(cached_at.saturating_add(MAX_CACHE_AGE_SECS));
                                resolved_expires_at = Some(bounded_exp);
                                if now >= bounded_exp.saturating_sub(60) {
                                    is_expired = true;
                                    warn!(
                                        "Cached master playlist for '{:?}' expired. Re-fetching...",
                                        slug
                                    );
                                }
                            } else {
                                let bounded_exp = cached_at.saturating_add(MAX_CACHE_AGE_SECS);
                                resolved_expires_at = Some(bounded_exp);
                                if now >= bounded_exp {
                                    is_expired = true;
                                    warn!(
                                        "Cached master playlist for '{:?}' with null expires_at exceeded max TTL (cached_at: {}). Re-fetching...",
                                        slug, cached_at
                                    );
                                }
                            }
                        }
                        Err(err) => {
                            warn!(
                                "Corrupted .metadata.json for '{:?}': {}. Re-fetching...",
                                slug, err
                            );
                            is_expired = true;
                        }
                    },
                    Err(err) => {
                        warn!(
                            "Failed to read .metadata.json for '{:?}': {}. Re-fetching...",
                            slug, err
                        );
                        is_expired = true;
                    }
                }
            } else if let Ok(content) = tokio::fs::read_to_string(&master_file).await {
                let mut detected_exp = extract_expiration_timestamp(&content, "");
                if detected_exp.is_none() {
                    if let Ok(mut entries) = tokio::fs::read_dir(&slug_dir).await {
                        while let Ok(Some(entry)) = entries.next_entry().await {
                            let fname = entry.file_name().to_string_lossy().to_string();
                            if fname.ends_with(".m3u8") && fname != "master.m3u8" {
                                if let Ok(sub_content) =
                                    tokio::fs::read_to_string(entry.path()).await
                                {
                                    if let Some(exp) =
                                        extract_expiration_timestamp(&sub_content, "")
                                    {
                                        if detected_exp.is_none() || detected_exp > Some(exp) {
                                            detected_exp = Some(exp);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(exp) = detected_exp {
                    let cached_at = tokio::fs::metadata(&master_file)
                        .await
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let bounded_exp = exp.min(cached_at.saturating_add(MAX_CACHE_AGE_SECS));
                    resolved_expires_at = Some(bounded_exp);
                    if now >= bounded_exp.saturating_sub(60) {
                        is_expired = true;
                        warn!(
                            "Legacy cached playlist for '{:?}' expired. Re-fetching...",
                            slug
                        );
                    } else {
                        let meta_json = serde_json::json!({
                            "cached_at": cached_at,
                            "expires_at": bounded_exp,
                            "source_url": ""
                        });
                        let _ = tokio::fs::write(&meta_path, meta_json.to_string()).await;
                    }
                } else if let Ok(fs_meta) = tokio::fs::metadata(&master_file).await {
                    if let Ok(modified) = fs_meta.modified() {
                        let mtime_secs = modified
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        let bounded_exp = mtime_secs.saturating_add(MAX_CACHE_AGE_SECS);
                        resolved_expires_at = Some(bounded_exp);
                        if now >= bounded_exp {
                            is_expired = true;
                            warn!(
                                "Legacy cached master playlist for '{:?}' is older than 4h (mtime: {}). Re-fetching...",
                                slug, mtime_secs
                            );
                        } else {
                            let meta_json = serde_json::json!({
                                "cached_at": mtime_secs,
                                "expires_at": bounded_exp,
                                "source_url": ""
                            });
                            let _ = tokio::fs::write(&meta_path, meta_json.to_string()).await;
                        }
                    }
                }
            }

            if !is_expired {
                if let Ok(content) = tokio::fs::read_to_string(&master_file).await {
                    if content.trim().starts_with("#EXTM3U") {
                        let ttl_exp = resolved_expires_at
                            .unwrap_or_else(|| now.saturating_add(MAX_CACHE_AGE_SECS));
                        self.set_memory_with_expiry(master_mem_key, content.clone(), ttl_exp);
                        self.warm_primary_variants_from_master(
                            slug,
                            ep,
                            season,
                            server,
                            &content,
                            ttl_exp,
                        );
                        return Ok((content, "disk_hit"));
                    }
                }
            }
            warn!(
                "Cached master.m3u8 for slug '{}' (ep: {:?}, season: {:?}, server: {:?}) is stale or corrupt. Re-crawling...",
                slug, ep, season, server
            );
        }

        self.crawl_and_cache_for_season_episode_server(slug, ep, season, server, db)
            .await
            .map(|content| (content, "origin_crawl"))
    }

    /// Pre-warm primary video (`v*.m3u8`), default audio (`a*.m3u8`), and primary subtitle (`s*.m3u8`)
    /// into RAM asynchronously so immediate `hls.js` requests hit warm memory without disk I/O.
    pub fn warm_primary_variants_from_master(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        master_content: &str,
        expires_at_epoch: u64,
    ) {
        let targets = extract_primary_variant_filenames(master_content);
        if targets.is_empty() {
            return;
        }
        let cache = self.clone();
        let slug_owned = slug.to_string();
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        tokio::spawn(async move {
            let mut join_set = tokio::task::JoinSet::new();
            for filename in targets {
                let mem_key = memory_cache_key(&slug_owned, ep, season, server, &filename);
                if cache.get_memory(&mem_key).is_some() {
                    continue;
                }
                let file_path = cache.file_path_for_season_ep_server(
                    &slug_owned,
                    ep,
                    season,
                    server,
                    &filename,
                );
                let cache_clone = cache.clone();
                join_set.spawn(async move {
                    if let Ok(content) = tokio::fs::read_to_string(&file_path).await {
                        if !content.trim().is_empty() {
                            cache_clone.set_memory_with_expiry(mem_key, content, expires_at_epoch);
                        }
                    }
                });
            }
            while join_set.join_next().await.is_some() {}
        });
    }

    pub async fn get_file(
        &self,
        slug: &str,
        file: &str,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_file_for_episode_server(slug, None, None, file, db)
            .await
    }

    pub async fn get_file_for_episode(
        &self,
        slug: &str,
        ep: Option<i32>,
        file: &str,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_file_for_episode_server(slug, ep, None, file, db)
            .await
    }

    pub async fn get_file_for_episode_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        server: Option<usize>,
        file: &str,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_file_for_season_episode_server(slug, ep, None, server, file, db)
            .await
    }

    pub async fn get_file_for_season_episode_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        file: &str,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_file_for_season_episode_server_with_source(slug, ep, season, server, file, db)
            .await
            .map(|(content, _)| content)
    }

    async fn try_lazy_fetch_child_from_metadata(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        file: &str,
    ) -> Result<String, (StatusCode, String)> {
        if !is_safe_filename(file) || file == ".metadata.json" || file == "master.m3u8" {
            return Err((StatusCode::BAD_REQUEST, "Invalid playlist filename".to_string()));
        }

        let slug_dir = self.cache_slug_dir_with_season_server(slug, ep, season, server);
        let meta_path = slug_dir.join(".metadata.json");
        let meta_str = tokio::fs::read_to_string(&meta_path)
            .await
            .map_err(|_| (StatusCode::NOT_FOUND, "Playlist metadata not found".to_string()))?;
        let meta: serde_json::Value = serde_json::from_str(&meta_str)
            .map_err(|_| (StatusCode::NOT_FOUND, "Playlist metadata unreadable".to_string()))?;

        let sub_url = meta
            .get("sub_urls")
            .and_then(|m| m.get(file))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                let source_url = meta.get("source_url").and_then(|v| v.as_str())?;
                let parsed_master = Url::parse(source_url).ok()?;
                Some(resolve_relative_url(&parsed_master, file))
            })
            .ok_or_else(|| (StatusCode::NOT_FOUND, "Child playlist URL not found".to_string()))?;

        let (sub_exp, processed) =
            fetch_and_cache_single_child_playlist(&slug_dir, file, &sub_url, season, server).await?;

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let meta_exp = meta
            .get("expires_at")
            .and_then(|v| v.as_u64())
            .unwrap_or_else(|| now.saturating_add(MAX_CACHE_AGE_SECS));
        let bounded_exp = sub_exp
            .unwrap_or(meta_exp)
            .min(meta_exp)
            .min(now.saturating_add(MAX_CACHE_AGE_SECS));
        self.set_memory_with_expiry(
            memory_cache_key(slug, ep, season, server, file),
            processed.clone(),
            bounded_exp,
        );
        Ok(processed)
    }

    async fn get_file_for_season_episode_server_with_source(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        file: &str,
        db: Option<&Database>,
    ) -> Result<(String, &'static str), (StatusCode, String)> {
        let file_mem_key = memory_cache_key(slug, ep, season, server, file);
        if let Some(cached) = self.get_memory(&file_mem_key) {
            return Ok((cached, "ram_hit"));
        }

        let file_path = self.file_path_for_season_ep_server(slug, ep, season, server, file);

        if let Ok(content) = tokio::fs::read_to_string(&file_path).await {
            if !content.trim().is_empty() {
                self.set_memory(file_mem_key, content.clone());
                return Ok((content, "disk_hit"));
            }
        }

        let sub_file = self
            .cache_slug_dir_with_season_server(slug, ep, season, server)
            .join("sub")
            .join(file);
        if let Ok(content) = tokio::fs::read_to_string(&sub_file).await {
            if !content.trim().is_empty() {
                self.set_memory(file_mem_key, content.clone());
                return Ok((content, "disk_hit"));
            }
        }

        if file.ends_with(".vtt") {
            return self
                .get_sub_for_season_episode_server_with_source(slug, ep, season, server, file, db)
                .await;
        }

        // Lazy on-demand fetch for non-eager multilingual audio/subtitle tracks stored in metadata
        if let Ok(processed) = self
            .try_lazy_fetch_child_from_metadata(slug, ep, season, server, file)
            .await
        {
            return Ok((processed, "origin_lazy"));
        }

        info!(
            "Sub-playlist file '{}' not found on disk for slug '{}' (ep: {:?}, season: {:?}, server: {:?}). Attempting self-healing crawl...",
            file, slug, ep, season, server
        );
        let _ = self
            .crawl_and_cache_for_season_episode_server(slug, ep, season, server, db)
            .await;

        if let Some(cached) = self.get_memory(&file_mem_key) {
            return Ok((cached, "origin_crawl"));
        }

        if let Ok(content) = tokio::fs::read_to_string(&file_path).await {
            self.set_memory(file_mem_key, content.clone());
            return Ok((content, "origin_crawl"));
        }

        if let Ok(processed) = self
            .try_lazy_fetch_child_from_metadata(slug, ep, season, server, file)
            .await
        {
            return Ok((processed, "origin_lazy"));
        }

        Err((
            StatusCode::NOT_FOUND,
            format!("Playlist file '{}' for slug '{}' not found", file, slug),
        ))
    }

    pub async fn get_sub_for_episode(
        &self,
        slug: &str,
        ep: Option<i32>,
        file: &str,
    ) -> Result<String, (StatusCode, String)> {
        self.get_sub_for_episode_server(slug, ep, None, file).await
    }

    pub async fn get_sub_for_episode_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        server: Option<usize>,
        file: &str,
    ) -> Result<String, (StatusCode, String)> {
        self.get_sub_for_season_episode_server(slug, ep, None, server, file)
            .await
    }

    pub async fn get_sub_for_season_episode_server(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        file: &str,
    ) -> Result<String, (StatusCode, String)> {
        self.get_sub_for_season_episode_server_with_db(slug, ep, season, server, file, None)
            .await
    }

    pub async fn get_sub_for_season_episode_server_with_db(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        file: &str,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.get_sub_for_season_episode_server_with_source(slug, ep, season, server, file, db)
            .await
            .map(|(content, _)| content)
    }

    async fn get_sub_for_season_episode_server_with_source(
        &self,
        slug: &str,
        ep: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        file: &str,
        db: Option<&Database>,
    ) -> Result<(String, &'static str), (StatusCode, String)> {
        if !is_safe_filename(file) {
            return Err((
                StatusCode::BAD_REQUEST,
                "Invalid subtitle filename".to_string(),
            ));
        }

        let sub_mem_key = memory_cache_key(slug, ep, season, server, &format!("sub/{}", file));
        if let Some(cached) = self.get_memory(&sub_mem_key) {
            return Ok((cached, "ram_hit"));
        }

        let slug_dir = self.cache_slug_dir_with_season_server(slug, ep, season, server);
        let sub_dir = slug_dir.join("sub");
        let sub_file = sub_dir.join(file);
        let direct_file = slug_dir.join(file);

        // 1. Serve immediately if already cached on disk
        if let Ok(content) = tokio::fs::read_to_string(&sub_file).await {
            if !content.trim().is_empty() {
                self.set_memory(sub_mem_key, content.clone());
                return Ok((content, "disk_hit"));
            }
        }
        if let Ok(content) = tokio::fs::read_to_string(&direct_file).await {
            if !content.trim().is_empty() {
                self.set_memory(sub_mem_key, content.clone());
                return Ok((content, "disk_hit"));
            }
        }

        // 2. Verify (slug, season, ep, server) exists in SQLite BEFORE creating directories or fetching upstream
        if let Some(database) = db {
            let db_clone = database.clone();
            let slug_owned = slug.to_string();
            let movie_opt = database
                .run_read_blocking(move || db_clone.get_movie_by_slug(&slug_owned))
                .await
                .map_err(|_| {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Internal database error".to_string(),
                    )
                })?;

            let Some(movie) = movie_opt else {
                return Err((
                    StatusCode::NOT_FOUND,
                    format!("Movie '{}' not found", slug),
                ));
            };

            let wanted_ep = ep.unwrap_or(1);
            let wanted_season = season.unwrap_or(1);
            let wanted_server = server.unwrap_or(0);

            if wanted_ep > 1 || wanted_season > 1 || !movie.episodes.is_empty() {
                let matched_ep = match_movie_episode(&movie, season, wanted_ep);
                if (wanted_ep > 1 || wanted_season > 1) && matched_ep.is_none() {
                    return Err((
                        StatusCode::NOT_FOUND,
                        format!(
                            "Episode {} (season {}) for slug '{}' is not available",
                            wanted_ep, wanted_season, slug
                        ),
                    ));
                }
                if wanted_server > 0 {
                    let has_srv = matched_ep.is_some_and(|e| {
                        wanted_server < e.sources.len() || wanted_server < e.servers.len()
                    }) || wanted_server < movie.servers.len();
                    if !has_srv {
                        return Err((
                            StatusCode::NOT_FOUND,
                            format!("Server {} for slug '{}' is not available", wanted_server, slug),
                        ));
                    }
                }
            } else if wanted_server > 0 && wanted_server >= movie.servers.len() {
                return Err((
                    StatusCode::NOT_FOUND,
                    format!("Server {} for slug '{}' is not available", wanted_server, slug),
                ));
            }
        }

        // 3. Fetch upstream https://fiml4k.fun/api/subs/<filename> with outbound host validation
        let upstream_url = format!("https://fiml4k.fun/api/subs/{}", file);
        let parsed_url = is_valid_remote_url(&upstream_url).map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                format!("Subtitle URL rejected by outbound policy: {}", e),
            )
        })?;

        let (resp, _) =
            fetch_stream_with_referer(&parsed_url, None, 3, Some("https://fiml4k.fun/"))
                .await
                .map_err(|(code, message)| (code, message.to_string()))?;

        let status = resp.status();
        if !status.is_success() {
            return Err((
                status,
                format!("Upstream subtitle request failed with status: {}", status),
            ));
        }

        let content = read_body_with_cap(resp, MAX_PLAYLIST_BYTES)
            .await
            .map_err(|(code, message)| (code, message.to_string()))
            .and_then(|body| {
                String::from_utf8(body)
                    .map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid UTF-8 subtitle".to_string()))
            })?;

        // 4. Cache to disk and memory
        if let Err(e) = tokio::fs::create_dir_all(&sub_dir).await {
            warn!("Failed to create sub directory {:?}: {}", sub_dir, e);
        }
        if let Err(e) = tokio::fs::write(&sub_file, &content).await {
            warn!("Failed to cache subtitle file {:?}: {}", sub_file, e);
        }
        self.set_memory(sub_mem_key, content.clone());

        info!(
            "Fetched and cached subtitle '{}' for slug '{}' (ep: {:?}, season: {:?}, server: {:?})",
            file, slug, ep, season, server
        );
        Ok((content, "origin_fetch"))
    }

    pub async fn crawl_and_cache(
        &self,
        slug: &str,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.crawl_and_cache_for_episode_server(slug, None, None, db)
            .await
    }

    pub async fn crawl_and_cache_for_episode(
        &self,
        slug: &str,
        ep_num: Option<i32>,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.crawl_and_cache_for_episode_server(slug, ep_num, None, db)
            .await
    }

    pub async fn crawl_and_cache_for_episode_server(
        &self,
        slug: &str,
        ep_num: Option<i32>,
        server: Option<usize>,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        self.crawl_and_cache_for_season_episode_server(slug, ep_num, None, server, db)
            .await
    }

    pub async fn crawl_and_cache_for_season_episode_server(
        &self,
        slug: &str,
        ep_num: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        let crawl_key = memory_cache_key(slug, ep_num, season, server, "master.m3u8");
        loop {
            let maybe_waiter = {
                let mut map = self.inflight_crawls.lock().await;
                if let Some(notify) = map.get(&crawl_key) {
                    Some(notify.clone())
                } else {
                    map.insert(crawl_key.clone(), Arc::new(tokio::sync::Notify::new()));
                    None
                }
            };

            if let Some(notify) = maybe_waiter {
                notify.notified().await;
                if let Some(cached) = self.get_memory(&crawl_key) {
                    return Ok(cached);
                }
                let master_path = self.master_path_for_season_ep_server(slug, ep_num, season, server);
                if let Ok(content) = tokio::fs::read_to_string(&master_path).await {
                    if content.trim().starts_with("#EXTM3U") {
                        return Ok(content);
                    }
                }
                continue;
            }
            break;
        }

        let res = self
            .crawl_and_cache_for_season_episode_server_inner(slug, ep_num, season, server, db)
            .await;

        let notify = {
            let mut map = self.inflight_crawls.lock().await;
            map.remove(&crawl_key)
        };
        if let Some(n) = notify {
            n.notify_waiters();
        }
        res
    }

    async fn crawl_and_cache_for_season_episode_server_inner(
        &self,
        slug: &str,
        ep_num: Option<i32>,
        season: Option<i32>,
        server: Option<usize>,
        db: Option<&Database>,
    ) -> Result<String, (StatusCode, String)> {
        info!(
            "Crawling upstream playlists for slug '{}' (ep: {:?}, season: {:?}, server: {:?})...",
            slug, ep_num, season, server
        );

        let requested_server = server.unwrap_or(0);
        let wanted_ep = ep_num.unwrap_or(1);
        let has_season_spec = season.unwrap_or(1) > 1;

        let movie_opt = if let Some(database) = db {
            let db_clone = database.clone();
            let slug_owned = slug.to_string();
            database
                .run_read_blocking(move || db_clone.get_movie_by_slug(&slug_owned))
                .await
                .ok()
                .flatten()
        } else {
            None
        };

        let not_available_msg = || {
            if requested_server == 0 {
                if let Some(s) = season.filter(|s| *s > 1) {
                    format!(
                        "Episode {} (season {}) for slug '{}' is not available",
                        wanted_ep, s, slug
                    )
                } else {
                    format!("Episode {} for slug '{}' is not available", wanted_ep, slug)
                }
            } else if let Some(s) = season.filter(|s| *s > 1) {
                format!(
                    "Episode {}, season {}, server {} for slug '{}' is not available",
                    wanted_ep, s, requested_server, slug
                )
            } else {
                format!(
                    "Episode {}, server {} for slug '{}' is not available",
                    wanted_ep, requested_server, slug
                )
            }
        };

        if db.is_some() && movie_opt.is_none() {
            if requested_server > 0 || wanted_ep > 1 || has_season_spec {
                return Err((StatusCode::NOT_FOUND, not_available_msg()));
            }
            return Err((
                StatusCode::NOT_FOUND,
                format!("No HLS stream URL available for slug '{}'", slug),
            ));
        }

        let db_source = movie_opt.as_ref().and_then(|movie| {
            if let Some(episode) = match_movie_episode(movie, season, wanted_ep) {
                episode
                    .sources
                    .get(requested_server)
                    .map(|source| normalize_upstream_hls_url(&source.hls_url))
                    .filter(|u| !u.trim().is_empty())
                    .or_else(|| {
                        episode
                            .servers
                            .get(requested_server)
                            .map(|source| normalize_upstream_hls_url(&source.hls_url))
                            .filter(|u| !u.trim().is_empty())
                    })
            } else if movie.episodes.is_empty() && wanted_ep == 1 && !has_season_spec {
                movie
                    .servers
                    .get(requested_server)
                    .map(|srv| normalize_upstream_hls_url(&srv.hls_url))
                    .filter(|u| !u.trim().is_empty())
                    .or_else(|| {
                        if requested_server == 0 {
                            movie
                                .get_primary_hls_url()
                                .map(|u| normalize_upstream_hls_url(&u))
                        } else {
                            None
                        }
                    })
            } else {
                None
            }
        });

        let mut master_hls_url = if requested_server > 0 || wanted_ep > 1 || has_season_spec {
            db_source.ok_or_else(|| (StatusCode::NOT_FOUND, not_available_msg()))?
        } else {
            match fetch_upstream_title_hls_for_season_episode_server(
                slug,
                Some(wanted_ep),
                season,
                server,
            )
            .await
            {
                Some(url) => normalize_upstream_hls_url(&url),
                None => db_source
                    .or_else(|| {
                        movie_opt
                            .as_ref()
                            .and_then(|m| m.get_primary_hls_url())
                            .map(|u| normalize_upstream_hls_url(&u))
                    })
                    .ok_or_else(|| {
                        (
                            StatusCode::NOT_FOUND,
                            format!("No HLS stream URL available for slug '{}'", slug),
                        )
                    })?,
            }
        };

        let master_url_parsed = is_valid_remote_url(&master_hls_url).map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                format!("Master HLS URL rejected by outbound policy: {}", e),
            )
        })?;

        let (mut master_resp, mut final_master_url) =
            fetch_stream_with_referer(&master_url_parsed, None, 3, Some("https://fiml4k.fun/"))
                .await
                .map_err(|(code, message)| (code, message.to_string()))?;

        // Refresh expired 403 / 404 / 410 stream tokens for BOTH single movies and multi-episode series
        if matches!(
            master_resp.status(),
            StatusCode::FORBIDDEN | StatusCode::NOT_FOUND | StatusCode::GONE
        ) {
            let fresh_url = fetch_upstream_title_hls_for_season_episode_server(
                slug,
                Some(wanted_ep),
                season,
                server,
            )
            .await
            .map(|u| normalize_upstream_hls_url(&u))
            .ok_or_else(|| {
                (
                    StatusCode::BAD_GATEWAY,
                    format!(
                        "Could not refresh stream token for slug '{}' (ep {}, season {:?}, server {:?})",
                        slug, wanted_ep, season, server
                    ),
                )
            })?;
            let fresh_parsed = is_valid_remote_url(&fresh_url).map_err(|e| {
                (
                    StatusCode::FORBIDDEN,
                    format!("Refreshed stream URL rejected by outbound policy: {}", e),
                )
            })?;
            master_hls_url = fresh_url;
            (master_resp, final_master_url) =
                fetch_stream_with_referer(&fresh_parsed, None, 3, Some("https://fiml4k.fun/"))
                    .await
                    .map_err(|(code, message)| (code, message.to_string()))?;
        }

        if !master_resp.status().is_success() {
            return Err((
                StatusCode::BAD_GATEWAY,
                format!(
                    "Upstream master playlist returned status {}",
                    master_resp.status()
                ),
            ));
        }

        let master_body = read_body_with_cap(master_resp, MAX_PLAYLIST_BYTES)
            .await
            .map_err(|(code, message)| (code, message.to_string()))
            .and_then(|body| {
                String::from_utf8(body)
                    .map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid UTF-8 playlist".to_string()))
            })?;

        if !master_body.trim().starts_with("#EXTM3U") {
            return Err((
                StatusCode::BAD_GATEWAY,
                "Upstream master response is not a valid M3U8 playlist".to_string(),
            ));
        }

        let movie_country = movie_opt.as_ref().and_then(|m| m.country.as_deref());
        let (rewritten_master, sub_playlists) =
            parse_master_and_extract_subs_for_season_server_with_country(
                &master_body,
                &final_master_url,
                season,
                server,
                movie_country,
            );

        let slug_dir = self.cache_slug_dir_with_season_server(slug, ep_num, season, server);
        tokio::fs::create_dir_all(&slug_dir).await.map_err(|e| {
            error!("Failed to create playlist directory {:?}: {}", slug_dir, e);
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to initialize playlist cache directory".to_string(),
            )
        })?;

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut expires_at = extract_expiration_timestamp(&master_body, &master_hls_url);
        if let Some(final_expiry) = extract_expiration_timestamp("", final_master_url.as_str()) {
            expires_at = Some(expires_at.map_or(final_expiry, |expiry| expiry.min(final_expiry)));
        }

        // Validate child playlists and store full URL map in metadata so zero tracks are ever lost
        let validated_subs: Vec<(String, String)> = sub_playlists
            .into_iter()
            .take(MAX_STORED_CHILD_PLAYLISTS)
            .collect();
        let mut sub_urls_map = serde_json::Map::new();
        for (filename, sub_url) in &validated_subs {
            if !is_safe_filename(filename)
                || filename == ".metadata.json"
                || filename == "master.m3u8"
            {
                warn!(
                    "Rejected unsafe child playlist filename '{}' for slug '{}'",
                    filename, slug
                );
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "Upstream master playlist contained invalid child filename".to_string(),
                ));
            }
            sub_urls_map.insert(
                filename.clone(),
                serde_json::Value::String(sub_url.clone()),
            );
        }

        let video_files = extract_video_variant_filenames(&rewritten_master);
        let eager_playlists = select_priority_child_playlists(
            &rewritten_master,
            &validated_subs,
            MAX_EAGER_CHILD_PLAYLISTS,
        );

        // Download prioritized child playlists (all video variants + default/vi/en audio & subs)
        // with bounded concurrency; remaining multilingual tracks are lazy-fetched on demand.
        let sub_sem = Arc::new(tokio::sync::Semaphore::new(SUB_PLAYLIST_CONCURRENCY));
        let mut join_set = tokio::task::JoinSet::new();
        for (filename, sub_url) in eager_playlists {
            let dir_clone = slug_dir.clone();
            let sem = sub_sem.clone();
            let fname_clone = filename.clone();
            join_set.spawn(async move {
                let _permit = sem.acquire_owned().await.ok()?;
                let (sub_exp, processed) = fetch_and_cache_single_child_playlist(
                    &dir_clone,
                    &fname_clone,
                    &sub_url,
                    season,
                    server,
                )
                .await
                .ok()?;
                Some((sub_exp, fname_clone, processed))
            });
        }

        let mut fetched_subs: Vec<(String, String)> = Vec::new();
        let mut fetched_video_count = 0usize;
        while let Some(res) = join_set.join_next().await {
            match res {
                Ok(Some((exp_opt, fname, processed))) => {
                    if let Some(exp) = exp_opt {
                        if expires_at.is_none() || expires_at > Some(exp) {
                            expires_at = Some(exp);
                        }
                    }
                    if video_files.contains(&fname) {
                        fetched_video_count += 1;
                    }
                    fetched_subs.push((fname, processed));
                }
                _ => {
                    warn!("Optional eager child playlist fetch failed for slug '{}'", slug);
                }
            }
        }
        if !video_files.is_empty() && fetched_video_count == 0 {
            return Err((
                StatusCode::BAD_GATEWAY,
                "Failed to fetch any video variant playlist".to_string(),
            ));
        }
        if video_files.is_empty() && !validated_subs.is_empty() && fetched_subs.is_empty() {
            return Err((
                StatusCode::BAD_GATEWAY,
                "Failed to fetch or store child playlist".to_string(),
            ));
        }

        let bounded_expires_at = expires_at
            .unwrap_or(now.saturating_add(MAX_CACHE_AGE_SECS))
            .min(now.saturating_add(MAX_CACHE_AGE_SECS));
        expires_at = Some(bounded_expires_at);
        let meta_json = serde_json::json!({
            "cached_at": now,
            "expires_at": expires_at,
            "source_url": master_hls_url,
            "sub_urls": sub_urls_map
        });
        let _ = tokio::fs::write(slug_dir.join(".metadata.json"), meta_json.to_string()).await;

        let master_dest = self.master_path_for_season_ep_server(slug, ep_num, season, server);
        tokio::fs::write(&master_dest, &rewritten_master)
            .await
            .map_err(|e| {
                error!("Failed to write master playlist {:?}: {}", master_dest, e);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Failed to store master playlist".to_string(),
                )
            })?;

        self.set_memory_with_expiry(
            memory_cache_key(slug, ep_num, season, server, "master.m3u8"),
            rewritten_master.clone(),
            bounded_expires_at,
        );
        for (fname, processed) in fetched_subs {
            self.set_memory_with_expiry(
                memory_cache_key(slug, ep_num, season, server, &fname),
                processed,
                bounded_expires_at,
            );
        }

        info!(
            "Cached all playlists for slug '{}' (ep: {:?}, season: {:?}, server: {:?}) to {:?}",
            slug, ep_num, season, server, slug_dir
        );
        Ok(rewritten_master)
    }
}

fn match_movie_episode(
    movie: &crate::models::Movie,
    season: Option<i32>,
    wanted: i32,
) -> Option<&crate::models::Episode> {
    match season {
        Some(s) => movie
            .episodes
            .iter()
            .find(|ep| ep.season == s && ep.episode == wanted)
            .or_else(|| {
                if wanted > 0 && (wanted as usize) <= movie.episodes.len() {
                    let cand = &movie.episodes[wanted as usize - 1];
                    if cand.season == s {
                        Some(cand)
                    } else {
                        None
                    }
                } else {
                    None
                }
            }),
        None => {
            let has_multi = movie.episodes.iter().any(|ep| ep.season > 1);
            if has_multi && wanted > 0 && (wanted as usize) <= movie.episodes.len() {
                let cand = &movie.episodes[wanted as usize - 1];
                if cand.episode != wanted {
                    Some(cand)
                } else {
                    movie.episodes.iter().find(|ep| ep.episode == wanted)
                }
            } else {
                movie.episodes.iter().find(|ep| ep.episode == wanted)
            }
        }
    }
}

fn cleanup_expired_dirs_sync(base_dir: &Path) -> Vec<String> {
    if !base_dir.exists() {
        return Vec::new();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let Ok(entries) = std::fs::read_dir(base_dir) else {
        return Vec::new();
    };

    let mut removed_slugs = Vec::new();
    for entry in entries.flatten() {
        let dir_path = entry.path();
        if !dir_path.is_dir() {
            continue;
        }

        let meta_path = dir_path.join(".metadata.json");
        let master_path = dir_path.join("master.m3u8");
        let is_expired = if meta_path.is_file() {
            match std::fs::read_to_string(&meta_path)
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            {
                Some(meta) => {
                    let cached_at = meta.get("cached_at").and_then(|v| v.as_u64()).unwrap_or(0);
                    let exp = meta
                        .get("expires_at")
                        .and_then(|v| v.as_u64())
                        .unwrap_or_else(|| cached_at.saturating_add(MAX_CACHE_AGE_SECS))
                        .min(cached_at.saturating_add(MAX_CACHE_AGE_SECS));
                    now >= exp
                }
                None => true,
            }
        } else {
            let ref_path = if master_path.exists() {
                &master_path
            } else {
                &dir_path
            };
            ref_path
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| now >= d.as_secs().saturating_add(MAX_CACHE_AGE_SECS))
                .unwrap_or(false)
        };

        if is_expired && std::fs::remove_dir_all(&dir_path).is_ok() {
            let dir_name = entry.file_name();
            let slug = extract_base_slug_from_cache_dir(&dir_name.to_string_lossy()).to_string();
            removed_slugs.push(slug);
        }
    }
    removed_slugs
}

pub fn parse_master_and_extract_subs(
    content: &str,
    master_url: &Url,
) -> (String, Vec<(String, String)>) {
    parse_master_and_extract_subs_for_server(content, master_url, None)
}

#[allow(dead_code)]
fn local_playlist_name(filename: &str, server: Option<usize>) -> String {
    local_playlist_name_with_season(filename, None, server)
}

fn local_playlist_name_with_season(
    filename: &str,
    season: Option<i32>,
    server: Option<usize>,
) -> String {
    let has_season = season.is_some() && season.unwrap_or(1) > 1;
    let has_server = server.is_some() && server.unwrap_or(0) > 0;
    match (has_season, has_server) {
        (true, true) => format!(
            "{}?season={}&server={}",
            filename,
            season.unwrap_or(1),
            server.unwrap_or(0)
        ),
        (true, false) => format!("{}?season={}", filename, season.unwrap_or(1)),
        (false, true) => format!("{}?server={}", filename, server.unwrap_or(0)),
        (false, false) => filename.to_owned(),
    }
}

pub fn parse_master_and_extract_subs_for_server(
    content: &str,
    master_url: &Url,
    server: Option<usize>,
) -> (String, Vec<(String, String)>) {
    parse_master_and_extract_subs_for_season_server(content, master_url, None, server)
}

fn extract_m3u8_attr(line: &str, key: &str) -> Option<String> {
    let prefix = format!("{}=", key);
    let rest = line.split_once(':').map(|(_, r)| r).unwrap_or(line);
    let mut pos = 0usize;
    let bytes = rest.as_bytes();
    while pos < bytes.len() {
        while pos < bytes.len() && (bytes[pos] == b',' || bytes[pos] == b' ' || bytes[pos] == b'\t') {
            pos += 1;
        }
        if rest[pos..].starts_with(&prefix) {
            let val_start = pos + prefix.len();
            if val_start < bytes.len() && bytes[val_start] == b'"' {
                let inner = &rest[val_start + 1..];
                if let Some(end_q) = inner.find('"') {
                    return Some(inner[..end_q].to_string());
                }
                return Some(inner.to_string());
            } else {
                let inner = &rest[val_start..];
                let end = inner.find(',').unwrap_or(inner.len());
                return Some(inner[..end].trim().to_string());
            }
        }
        // Advance past current attribute key=value (respecting quoted commas)
        let mut in_quotes = false;
        while pos < bytes.len() {
            let b = bytes[pos];
            if b == b'"' {
                in_quotes = !in_quotes;
            } else if b == b',' && !in_quotes {
                pos += 1;
                break;
            }
            pos += 1;
        }
    }
    None
}

fn has_standalone_token(text: &str, tokens: &[&str]) -> bool {
    let lower = text.to_lowercase();
    for raw in lower.split(|c: char| !c.is_alphanumeric()) {
        if tokens.contains(&raw) {
            return true;
        }
    }
    false
}

fn fold_vietnamese_to_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        // Skip Unicode combining diacritical marks (handles NFD-decomposed Vietnamese)
        if matches!(c, '\u{0300}'..='\u{036F}') {
            continue;
        }
        let mapped = match c {
            'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ấ' | 'ầ'
            | 'ẩ' | 'ẫ' | 'ậ' | 'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ'
            | 'Ặ' | 'Â' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'a',
            'đ' | 'Đ' => 'd',
            'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ' | 'È' | 'É' | 'Ẻ'
            | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ' => 'e',
            'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' | 'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'i',
            'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ớ' | 'ờ'
            | 'ở' | 'ỡ' | 'ợ' | 'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ'
            | 'Ộ' | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ' => 'o',
            'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự' | 'Ù' | 'Ú' | 'Ủ'
            | 'Ũ' | 'Ụ' | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự' => 'u',
            'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' | 'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'y',
            other => other,
        };
        for lc in mapped.to_lowercase() {
            out.push(lc);
        }
    }
    out.trim().to_string()
}

fn has_vietnamese_specific_chars(input: &str) -> bool {
    input.chars().any(|c| {
        matches!(
            c,
            'ă' | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ'
                | 'Ă' | 'Ắ' | 'Ằ' | 'Ẳ' | 'Ẵ' | 'Ặ'
                | 'ả' | 'ã' | 'ạ' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ'
                | 'Ả' | 'Ã' | 'Ạ' | 'Ấ' | 'Ầ' | 'Ẩ' | 'Ẫ' | 'Ậ'
                | 'đ' | 'Đ'
                | 'ẻ' | 'ẽ' | 'ẹ' | 'ế' | 'ề' | 'ể' | 'ễ' | 'ệ'
                | 'Ẻ' | 'Ẽ' | 'Ẹ' | 'Ế' | 'Ề' | 'Ể' | 'Ễ' | 'Ệ'
                | 'ỉ' | 'ĩ' | 'ị' | 'Ỉ' | 'Ĩ' | 'Ị'
                | 'ỏ' | 'õ' | 'ọ' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ'
                | 'Ỏ' | 'Õ' | 'Ọ' | 'Ố' | 'Ồ' | 'Ổ' | 'Ỗ' | 'Ộ'
                | 'ơ' | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ'
                | 'Ơ' | 'Ớ' | 'Ờ' | 'Ở' | 'Ỡ' | 'Ợ'
                | 'ủ' | 'ũ' | 'ụ'
                | 'Ủ' | 'Ũ' | 'Ụ'
                | 'ư' | 'ứ' | 'ừ' | 'ử' | 'ữ' | 'ự'
                | 'Ư' | 'Ứ' | 'Ừ' | 'Ử' | 'Ữ' | 'Ự'
                | 'ỷ' | 'ỹ' | 'ỵ' | 'Ỷ' | 'Ỹ' | 'Ỵ'
                | '\u{0309}' | '\u{0323}' | '\u{031B}'
        )
    })
}

fn is_vietnamese_media_line(line: &str) -> bool {
    let lang = extract_m3u8_attr(line, "LANGUAGE")
        .map(|v| v.trim().to_lowercase())
        .unwrap_or_default();
    if lang == "vi" || lang == "vie" || lang == "vn" || lang.starts_with("vi-") || lang.starts_with("vie-") {
        return true;
    }

    let Some(name) = extract_m3u8_attr(line, "NAME") else {
        return false;
    };
    let folded = fold_vietnamese_to_ascii(&name);

    const STRONG_VI_PHRASES: &[&str] = &[
        "viet",
        "tieng viet",
        "thuyet minh",
        "thuyetminh",
        "long tieng",
        "longtieng",
        "vietsub",
        "sub viet",
        "phu de viet",
        "giong nam",
        "giong nu",
        "lac phi",
        "lac-phi",
    ];
    if STRONG_VI_PHRASES.iter().any(|p| folded.contains(p)) {
        return true;
    }

    let lang_unset = lang.is_empty() || matches!(lang.as_str(), "und" | "zxx" | "mul" | "mis");
    if lang_unset {
        if has_vietnamese_specific_chars(&name) {
            return true;
        }
        const STUDIO_VI_KEYWORDS: &[&str] = &[
            "uslt",
            "ffvn",
            "sanyang",
            "sctv",
            "htv",
            "vtc9",
            "vieon",
            "3changtrai",
        ];
        if STUDIO_VI_KEYWORDS.iter().any(|k| folded.contains(k)) {
            return true;
        }
        if has_standalone_token(&folded, &["vi", "vie", "vn", "tm", "lt", "vtv", "vav", "adt"]) {
            return true;
        }
    } else if has_standalone_token(&folded, &["vi", "vie", "vn"]) {
        return true;
    }

    false
}

fn is_original_audio_line(line: &str) -> bool {
    let name = extract_m3u8_attr(line, "NAME").unwrap_or_default();
    let folded = fold_vietnamese_to_ascii(&name);
    folded.contains("[original]")
        || folded.contains("(original)")
        || folded.contains("[goc]")
        || folded.contains("(goc)")
}

fn is_descriptive_audio_line(line: &str) -> bool {
    let name_lower = extract_m3u8_attr(line, "NAME")
        .unwrap_or_default()
        .to_lowercase();
    name_lower.contains("[descriptive]")
        || name_lower.contains("(descriptive)")
        || name_lower.contains("audio description")
}

fn country_preferred_lang_markers(
    country: Option<&str>,
) -> (&'static [&'static str], &'static [&'static str], bool) {
    let Some(raw) = country else {
        return (&[], &[], false);
    };
    let c = fold_vietnamese_to_ascii(raw);
    match c.as_str() {
        "viet nam" | "vn" | "vietnam" => (&["vie", "vi"], &["viet"], true),
        "han quoc" | "kr" | "korea" => (&["kor", "ko"], &["korean", "han quoc", "한국어"], false),
        "nhat ban" | "jp" | "japan" => (&["jpn", "ja"], &["japanese", "nhat", "日本語"], false),
        "hong kong" | "hk" => (
            &["yue", "chi", "zho", "zh"],
            &["cantonese", "mandarin", "chinese", "粤语", "国语"],
            false,
        ),
        "trung quoc" | "cn" | "china" | "dai loan" | "tw" | "taiwan" => (
            &["chi", "zho", "zh", "cmn"],
            &["mandarin", "chinese", "guoyu", "国语", "中文"],
            false,
        ),
        "thai lan" | "th" | "thailand" => (&["tha", "th"], &["thai", "ไทย"], false),
        "phap" | "fr" | "france" => (&["fre", "fra", "fr"], &["french", "francais"], false),
        "tay ban nha" | "es" | "spain" | "mx" | "mexico" => {
            (&["spa", "es"], &["spanish", "espanol"], false)
        }
        "duc" | "de" | "germany" => (&["ger", "deu", "de"], &["german", "deutsch"], false),
        "y" | "it" | "italy" => (&["ita", "it"], &["italian", "italiano"], false),
        "an do" | "in" | "india" => (
            &["hin", "hi", "tam", "tel", "mal"],
            &["hindi", "tamil", "telugu"],
            false,
        ),
        "nga" | "ru" | "russia" => (&["rus", "ru"], &["russian", "русский"], false),
        "thuy dien" | "se" | "sweden" => (&["swe", "sv"], &["swedish", "svenska"], false),
        "ba lan" | "pl" | "poland" => (&["pol", "pl"], &["polish", "polski"], false),
        "indonesia" | "id" => (&["ind", "id"], &["indonesian"], false),
        "philippines" | "ph" => (&["tgl", "fil", "tl"], &["tagalog", "filipino"], false),
        "tho nhi ky" | "tr" | "turkey" => (&["tur", "tr"], &["turkish", "turkce"], false),
        "brazil" | "br" => (&["por", "pt"], &["portuguese", "portugues"], false),
        "au my" | "my" | "anh" | "us" | "uk" | "gb" | "ca" | "canada" | "au" | "uc" | "nz"
        | "ie" => (&["eng", "en"], &["english", "tieng anh"], false),
        _ => (&[], &[], false),
    }
}

fn matches_country_language(line: &str, lang_codes: &[&str], name_keywords: &[&str]) -> bool {
    if lang_codes.is_empty() && name_keywords.is_empty() {
        return false;
    }
    if let Some(lang) = extract_m3u8_attr(line, "LANGUAGE") {
        let l = lang.trim().to_lowercase();
        if lang_codes
            .iter()
            .any(|code| l == *code || l.starts_with(&format!("{}-", code)))
        {
            return true;
        }
    }
    let name = extract_m3u8_attr(line, "NAME").unwrap_or_default();
    let lower = name.to_lowercase();
    let folded = fold_vietnamese_to_ascii(&name);
    name_keywords
        .iter()
        .any(|kw| lower.contains(kw) || folded.contains(kw))
}

fn score_original_audio_line(line: &str, country: Option<&str>) -> i32 {
    let (lang_codes, name_keywords, _) = country_preferred_lang_markers(country);
    let is_original = is_original_audio_line(line);
    let matches_country = matches_country_language(line, lang_codes, name_keywords);
    let is_en = is_english_media_line(line);
    let is_stereo = is_stereo_audio_line(line);
    let is_default = extract_m3u8_attr(line, "DEFAULT")
        .map(|v| v.eq_ignore_ascii_case("YES"))
        .unwrap_or(false);

    let mut score = if is_original {
        700 + if is_stereo { 50 } else { 0 }
    } else if matches_country {
        let hk_bonus = country
            .map(|raw| {
                let c = fold_vietnamese_to_ascii(raw);
                if c == "hong kong" || c == "hk" {
                    let lang = extract_m3u8_attr(line, "LANGUAGE")
                        .unwrap_or_default()
                        .to_lowercase();
                    let name = extract_m3u8_attr(line, "NAME")
                        .unwrap_or_default()
                        .to_lowercase();
                    if lang == "yue" || name.contains("cantonese") || name.contains("粤语") {
                        20
                    } else {
                        0
                    }
                } else {
                    0
                }
            })
            .unwrap_or(0);
        600 + if is_stereo { 50 } else { 0 } + hk_bonus
    } else if is_default {
        400 + if is_stereo { 50 } else { 0 }
    } else if is_en {
        300 + if is_stereo { 50 } else { 0 }
    } else if is_stereo {
        100
    } else {
        10
    };

    if is_descriptive_audio_line(line) {
        score -= 250;
    }
    score
}

fn is_english_media_line(line: &str) -> bool {
    if let Some(lang) = extract_m3u8_attr(line, "LANGUAGE") {
        let l = lang.trim().to_lowercase();
        if l == "en" || l == "eng" || l.starts_with("en-") || l.starts_with("eng-") {
            return true;
        }
    }
    if let Some(name) = extract_m3u8_attr(line, "NAME") {
        let n = name.trim().to_lowercase();
        if n.contains("english")
            || n.contains("tiếng anh")
            || n.contains("tieng anh")
            || has_standalone_token(&n, &["eng", "en"])
        {
            return true;
        }
    }
    false
}

fn is_stereo_audio_line(line: &str) -> bool {
    if let Some(ch) = extract_m3u8_attr(line, "CHANNELS") {
        let ch_trim = ch.trim();
        if ch_trim == "2" {
            return true;
        }
        if ch_trim == "6" || ch_trim == "8" {
            return false;
        }
    }
    let name_lower = extract_m3u8_attr(line, "NAME")
        .unwrap_or_default()
        .to_lowercase();
    if name_lower.contains("stereo") || name_lower.contains("2ch") {
        return true;
    }
    !(name_lower.contains("6ch")
        || name_lower.contains("8ch")
        || name_lower.contains("5.1")
        || name_lower.contains("7.1")
        || name_lower.contains("eac3")
        || name_lower.contains("ac3"))
}

fn split_m3u8_tag_attrs(line: &str) -> (&str, Vec<String>) {
    let Some((tag, rest)) = line.split_once(':') else {
        return (line, Vec::new());
    };
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    let bytes = rest.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if b == b',' && !in_quotes {
            let seg = rest[start..i].trim();
            if !seg.is_empty() {
                parts.push(seg.to_string());
            }
            start = i + 1;
        }
    }
    let tail = rest[start..].trim();
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    (tag, parts)
}

fn set_media_default_flags(line: &str, is_default: bool, is_autoselect: bool) -> String {
    let (tag, attrs) = split_m3u8_tag_attrs(line);
    if attrs.is_empty() {
        return line.to_string();
    }
    let def_val = if is_default { "YES" } else { "NO" };
    let auto_val = if is_autoselect { "YES" } else { "NO" };
    let mut out = Vec::with_capacity(attrs.len() + 2);
    let mut saw_def = false;
    let mut saw_auto = false;
    for attr in attrs {
        if attr.starts_with("DEFAULT=") {
            out.push(format!("DEFAULT={}", def_val));
            saw_def = true;
        } else if attr.starts_with("AUTOSELECT=") {
            out.push(format!("AUTOSELECT={}", auto_val));
            saw_auto = true;
        } else {
            out.push(attr);
        }
    }
    if !saw_def {
        out.push(format!("DEFAULT={}", def_val));
    }
    if !saw_auto {
        out.push(format!("AUTOSELECT={}", auto_val));
    }
    format!("{}:{}", tag, out.join(","))
}

fn strip_stream_inf_attr(line: &str, key: &str) -> String {
    let (tag, attrs) = split_m3u8_tag_attrs(line);
    if attrs.is_empty() {
        return line.to_string();
    }
    let prefix = format!("{}=", key);
    let out: Vec<String> = attrs
        .into_iter()
        .filter(|attr| !attr.starts_with(&prefix))
        .collect();
    if out.is_empty() {
        tag.to_string()
    } else {
        format!("{}:{}", tag, out.join(","))
    }
}

/// Filter an HLS master playlist so each movie keeps its true original audio as
/// `DEFAULT=YES` (using `country`, `[Original]`/`[Gốc]` tags, and upstream `DEFAULT=YES`),
/// keeps Vietnamese dub audio alongside it as `DEFAULT=NO,AUTOSELECT=YES`, and keeps
/// ONLY Vietnamese subtitles (`DEFAULT=YES` on the first Vietnamese subtitle).
/// Drops empty audio groups from `#EXT-X-STREAM-INF` variants (while keeping at least
/// one variant) and strips empty `SUBTITLES="..."` references.
pub fn filter_master_playlist_vietnamese_only(master_content: &str) -> String {
    filter_master_playlist_vietnamese_only_with_country(master_content, None)
}

pub fn filter_master_playlist_vietnamese_only_with_country(
    master_content: &str,
    country: Option<&str>,
) -> String {
    struct MediaEntry {
        line_idx: usize,
        group_id: String,
        line: String,
    }

    let raw_lines: Vec<&str> = master_content.lines().collect();
    let mut audio_entries: Vec<MediaEntry> = Vec::new();
    let mut sub_entries: Vec<MediaEntry> = Vec::new();

    for (idx, line) in raw_lines.iter().enumerate() {
        let trimmed = line.trim();
        if !trimmed.starts_with("#EXT-X-MEDIA:") {
            continue;
        }
        let media_type = extract_m3u8_attr(trimmed, "TYPE").unwrap_or_default();
        let group_id = extract_m3u8_attr(trimmed, "GROUP-ID").unwrap_or_default();
        if media_type.eq_ignore_ascii_case("AUDIO") {
            audio_entries.push(MediaEntry {
                line_idx: idx,
                group_id,
                line: trimmed.to_string(),
            });
        } else if media_type.eq_ignore_ascii_case("SUBTITLES") {
            sub_entries.push(MediaEntry {
                line_idx: idx,
                group_id,
                line: trimmed.to_string(),
            });
        }
    }

    let has_any_vi_audio = audio_entries
        .iter()
        .any(|e| is_vietnamese_media_line(&e.line));
    let mut kept_audio: HashMap<usize, (bool, bool)> = HashMap::new();
    let mut surviving_audio_groups: HashSet<String> = HashSet::new();

    if has_any_vi_audio {
        let (_, _, is_vietnam_origin) = country_preferred_lang_markers(country);
        let mut vi_is_original_groups: HashSet<String> = HashSet::new();
        for e in &audio_entries {
            if is_vietnamese_media_line(&e.line) {
                surviving_audio_groups.insert(e.group_id.clone());
                if is_vietnam_origin || is_original_audio_line(&e.line) {
                    vi_is_original_groups.insert(e.group_id.clone());
                }
            }
        }
        // Keep 1 best original audio track per surviving group (unless Vietnamese itself is original)
        let mut best_orig_by_group: HashMap<String, (usize, i32)> = HashMap::new();
        for e in &audio_entries {
            if is_vietnamese_media_line(&e.line)
                || !surviving_audio_groups.contains(&e.group_id)
                || vi_is_original_groups.contains(&e.group_id)
            {
                continue;
            }
            let score = score_original_audio_line(&e.line, country);
            match best_orig_by_group.get(&e.group_id) {
                Some((_, prev_score)) if *prev_score >= score => {}
                _ => {
                    best_orig_by_group.insert(e.group_id.clone(), (e.line_idx, score));
                }
            }
        }
        // Original audio is DEFAULT=YES; Vietnamese dub stays alongside as DEFAULT=NO,AUTOSELECT=YES.
        let mut group_has_default: HashSet<String> = HashSet::new();
        for (gid, (orig_idx, _)) in best_orig_by_group {
            kept_audio.insert(orig_idx, (true, true));
            group_has_default.insert(gid);
        }
        for e in &audio_entries {
            if is_vietnamese_media_line(&e.line) {
                let is_default = group_has_default.insert(e.group_id.clone());
                kept_audio.insert(e.line_idx, (is_default, true));
            }
        }
    } else {
        let mut best_by_group: HashMap<String, (usize, i32)> = HashMap::new();
        for e in &audio_entries {
            let score = score_original_audio_line(&e.line, country);
            match best_by_group.get(&e.group_id) {
                Some((_, prev_score)) if *prev_score >= score => {}
                _ => {
                    best_by_group.insert(e.group_id.clone(), (e.line_idx, score));
                }
            }
        }
        for (gid, (line_idx, _)) in best_by_group {
            kept_audio.insert(line_idx, (true, true));
            surviving_audio_groups.insert(gid);
        }
    }

    let mut kept_subs: HashMap<usize, (bool, bool)> = HashMap::new();
    let mut surviving_sub_groups: HashSet<String> = HashSet::new();
    let mut sub_group_has_default: HashSet<String> = HashSet::new();
    for e in &sub_entries {
        if is_vietnamese_media_line(&e.line) {
            let is_first = sub_group_has_default.insert(e.group_id.clone());
            kept_subs.insert(e.line_idx, (is_first, true));
            surviving_sub_groups.insert(e.group_id.clone());
        }
    }

    // Check whether at least one STREAM-INF variant survives audio-group pruning
    let had_any_audio = !audio_entries.is_empty();
    let mut has_surviving_variant = false;
    if had_any_audio {
        for line in &raw_lines {
            let trimmed = line.trim();
            if !trimmed.starts_with("#EXT-X-STREAM-INF:") {
                continue;
            }
            match extract_m3u8_attr(trimmed, "AUDIO") {
                None => {
                    has_surviving_variant = true;
                    break;
                }
                Some(gid) if surviving_audio_groups.contains(&gid) => {
                    has_surviving_variant = true;
                    break;
                }
                _ => {}
            }
        }
    } else {
        has_surviving_variant = true;
    }

    let mut out_lines: Vec<String> = Vec::with_capacity(raw_lines.len());
    let mut skip_next_uri = false;

    for (idx, line) in raw_lines.iter().enumerate() {
        let trimmed = line.trim();
        if skip_next_uri {
            if trimmed.is_empty() {
                continue;
            }
            if !trimmed.starts_with('#') {
                skip_next_uri = false;
                continue;
            }
            skip_next_uri = false;
        }

        if trimmed.starts_with("#EXT-X-MEDIA:") {
            let media_type = extract_m3u8_attr(trimmed, "TYPE").unwrap_or_default();
            if media_type.eq_ignore_ascii_case("AUDIO") {
                if let Some(&(is_def, is_auto)) = kept_audio.get(&idx) {
                    out_lines.push(set_media_default_flags(trimmed, is_def, is_auto));
                }
                continue;
            }
            if media_type.eq_ignore_ascii_case("SUBTITLES") {
                if let Some(&(is_def, is_auto)) = kept_subs.get(&idx) {
                    out_lines.push(set_media_default_flags(trimmed, is_def, is_auto));
                }
                continue;
            }
            out_lines.push((*line).to_string());
            continue;
        }

        if trimmed.starts_with("#EXT-X-STREAM-INF:") {
            let drop_variant = had_any_audio
                && has_surviving_variant
                && extract_m3u8_attr(trimmed, "AUDIO")
                    .map(|gid| !surviving_audio_groups.contains(&gid))
                    .unwrap_or(false);
            if drop_variant {
                skip_next_uri = true;
                continue;
            }

            let rewritten = match extract_m3u8_attr(trimmed, "SUBTITLES") {
                Some(gid) if !surviving_sub_groups.contains(&gid) => {
                    strip_stream_inf_attr(trimmed, "SUBTITLES")
                }
                _ => (*line).to_string(),
            };
            out_lines.push(rewritten);
            continue;
        }

        out_lines.push((*line).to_string());
    }

    out_lines.join("\n")
}

pub fn parse_master_and_extract_subs_for_season_server(
    content: &str,
    master_url: &Url,
    season: Option<i32>,
    server: Option<usize>,
) -> (String, Vec<(String, String)>) {
    parse_master_and_extract_subs_for_season_server_with_country(
        content,
        master_url,
        season,
        server,
        None,
    )
}

pub fn parse_master_and_extract_subs_for_season_server_with_country(
    content: &str,
    master_url: &Url,
    season: Option<i32>,
    server: Option<usize>,
    country: Option<&str>,
) -> (String, Vec<(String, String)>) {
    let filtered_content = filter_master_playlist_vietnamese_only_with_country(content, country);
    let mut lines = Vec::new();
    let mut sub_playlists = Vec::new();
    let mut is_stream_inf = false;

    for line in filtered_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            lines.push(line.to_string());
            continue;
        }

        if trimmed.starts_with("#EXT-X-STREAM-INF:") {
            is_stream_inf = true;
            lines.push(line.to_string());
            continue;
        }

        if is_stream_inf && !trimmed.starts_with('#') {
            is_stream_inf = false;
            let filename = extract_filename(trimmed);
            if is_safe_filename(&filename) && filename != ".metadata.json" && filename != "master.m3u8" {
                let full_url = resolve_relative_url(master_url, trimmed);
                sub_playlists.push((filename.clone(), full_url));
                lines.push(local_playlist_name_with_season(&filename, season, server));
            }
            continue;
        }

        if trimmed.starts_with('#') && trimmed.contains("URI=\"") {
            let rewritten_line = URI_REGEX.replace_all(line, |caps: &regex::Captures| {
                let sub_uri = &caps[1];
                let filename = extract_filename(sub_uri);
                if is_safe_filename(&filename)
                    && filename != ".metadata.json"
                    && filename != "master.m3u8"
                {
                    let full_url = resolve_relative_url(master_url, sub_uri);
                    sub_playlists.push((filename.clone(), full_url));
                    format!(
                        "URI=\"{}\"",
                        local_playlist_name_with_season(&filename, season, server)
                    )
                } else {
                    caps[0].to_string()
                }
            });
            lines.push(rewritten_line.to_string());
            continue;
        }

        lines.push(line.to_string());
    }

    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for (name, url) in sub_playlists {
        if seen.insert(name.clone()) {
            deduped.push((name, url));
        }
    }

    (lines.join("\n"), deduped)
}

async fn fetch_and_cache_single_child_playlist(
    slug_dir: &Path,
    filename: &str,
    sub_url: &str,
    season: Option<i32>,
    server: Option<usize>,
) -> Result<(Option<u64>, String), (StatusCode, String)> {
    if !is_safe_filename(filename) || filename == ".metadata.json" || filename == "master.m3u8" {
        return Err((StatusCode::BAD_REQUEST, "Invalid child playlist filename".to_string()));
    }
    let parsed_sub = is_valid_remote_url(sub_url)
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let (resp, final_sub_url) =
        fetch_stream_with_referer(&parsed_sub, None, 3, Some("https://fiml4k.fun/"))
            .await
            .map_err(|(code, msg)| (code, msg.to_string()))?;
    if !resp.status().is_success() {
        return Err((
            StatusCode::BAD_GATEWAY,
            "Upstream child playlist request failed".to_string(),
        ));
    }
    let sub_body = read_body_with_cap(resp, MAX_PLAYLIST_BYTES)
        .await
        .map_err(|(code, msg)| (code, msg.to_string()))
        .and_then(|bytes| {
            String::from_utf8(bytes)
                .map_err(|_| (StatusCode::BAD_GATEWAY, "Invalid UTF-8 child playlist".to_string()))
        })?;
    if !sub_body.trim().starts_with("#EXTM3U") {
        return Err((
            StatusCode::BAD_GATEWAY,
            "Upstream child response is not a valid M3U8 playlist".to_string(),
        ));
    }
    let sub_exp = extract_expiration_timestamp(&sub_body, sub_url);
    let sub_exp = match extract_expiration_timestamp("", final_sub_url.as_str()) {
        Some(final_expiry) => Some(sub_exp.map_or(final_expiry, |expiry| expiry.min(final_expiry))),
        None => sub_exp,
    };
    let processed =
        process_sub_playlist_for_season_server(&sub_body, &final_sub_url, season, server);
    tokio::fs::create_dir_all(slug_dir).await.map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Failed to create playlist directory".to_string(),
        )
    })?;
    tokio::fs::write(slug_dir.join(filename), &processed)
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to write child playlist".to_string(),
            )
        })?;
    Ok((sub_exp, processed))
}

fn extract_video_variant_filenames(master_content: &str) -> HashSet<String> {
    let mut videos = HashSet::new();
    let mut is_stream_inf = false;
    for line in master_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("#EXT-X-STREAM-INF:") {
            is_stream_inf = true;
            continue;
        }
        if is_stream_inf && !trimmed.starts_with('#') {
            is_stream_inf = false;
            let fname = extract_filename(trimmed);
            if is_safe_filename(&fname) && fname.ends_with(".m3u8") {
                videos.insert(fname);
            }
        }
    }
    videos
}

fn is_vi_or_en_media_line(line: &str) -> (bool, bool) {
    let lower = line.to_ascii_lowercase();
    let is_vi = lower.contains("language=\"vie\"")
        || lower.contains("language=\"vi\"")
        || lower.contains("vietnamese")
        || lower.contains("tiếng việt")
        || lower.contains("vietsub")
        || lower.contains("lồng tiếng");
    let is_en = lower.contains("language=\"eng\"")
        || lower.contains("language=\"en\"")
        || lower.contains("english");
    (is_vi, is_en)
}

pub fn select_priority_child_playlists(
    master_content: &str,
    sub_playlists: &[(String, String)],
    max_eager: usize,
) -> Vec<(String, String)> {
    let video_files = extract_video_variant_filenames(master_content);
    let mut audio_default = HashSet::new();
    let mut audio_vi = HashSet::new();
    let mut audio_en = HashSet::new();
    let mut sub_vi = HashSet::new();
    let mut sub_en = HashSet::new();

    for line in master_content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("#EXT-X-MEDIA:") || !trimmed.contains("URI=\"") {
            continue;
        }
        let Some(caps) = URI_REGEX.captures(trimmed) else {
            continue;
        };
        let fname = extract_filename(&caps[1]);
        if !is_safe_filename(&fname) || !fname.ends_with(".m3u8") {
            continue;
        }
        let (is_vi, is_en) = is_vi_or_en_media_line(trimmed);
        if trimmed.contains("TYPE=AUDIO") {
            if trimmed.contains("DEFAULT=YES") {
                audio_default.insert(fname.clone());
            }
            if is_vi {
                audio_vi.insert(fname.clone());
            }
            if is_en {
                audio_en.insert(fname);
            }
        } else if trimmed.contains("TYPE=SUBTITLES") {
            if trimmed.contains("DEFAULT=YES") || is_vi {
                sub_vi.insert(fname.clone());
            }
            if is_en {
                sub_en.insert(fname);
            }
        }
    }

    let url_map: HashMap<&str, &str> = sub_playlists
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();

    let mut chosen = Vec::new();
    let mut seen = HashSet::new();
    fn try_push(
        chosen: &mut Vec<(String, String)>,
        seen: &mut HashSet<String>,
        url_map: &HashMap<&str, &str>,
        name: &str,
        cap: Option<usize>,
    ) -> bool {
        if let Some(c) = cap {
            if chosen.len() >= c {
                return false;
            }
        }
        if let Some(url) = url_map.get(name) {
            if seen.insert(name.to_string()) {
                chosen.push((name.to_string(), (*url).to_string()));
                return true;
            }
        }
        false
    }

    // Tier 1: ALL video variants (never truncated regardless of max_eager)
    for (name, _) in sub_playlists {
        if video_files.contains(name) {
            try_push(&mut chosen, &mut seen, &url_map, name, None);
        }
    }

    // Tier 2: up to 6 priority audio tracks (default, then vi, then en)
    let audio_cap = Some(chosen.len().saturating_add(6).min(max_eager));
    for (name, _) in sub_playlists {
        if audio_default.contains(name) {
            try_push(&mut chosen, &mut seen, &url_map, name, audio_cap);
        }
    }
    for (name, _) in sub_playlists {
        if audio_vi.contains(name) {
            try_push(&mut chosen, &mut seen, &url_map, name, audio_cap);
        }
    }
    for (name, _) in sub_playlists {
        if audio_en.contains(name) {
            try_push(&mut chosen, &mut seen, &url_map, name, audio_cap);
        }
    }

    // Tier 3: up to 4 priority subtitle tracks (vi/default, then en)
    let sub_cap = Some(chosen.len().saturating_add(4).min(max_eager));
    for (name, _) in sub_playlists {
        if sub_vi.contains(name) {
            try_push(&mut chosen, &mut seen, &url_map, name, sub_cap);
        }
    }
    for (name, _) in sub_playlists {
        if sub_en.contains(name) {
            try_push(&mut chosen, &mut seen, &url_map, name, sub_cap);
        }
    }

    // Tier 4: backfill any remaining slots up to max_eager
    for (name, _) in sub_playlists {
        if chosen.len() >= max_eager {
            break;
        }
        try_push(&mut chosen, &mut seen, &url_map, name, Some(max_eager));
    }

    chosen
}

/// Extract primary video variant (`v*.m3u8`), default audio track (`a*.m3u8`),
/// and primary subtitle playlist (`s*.m3u8`) filenames from a local master playlist.
fn extract_primary_variant_filenames(master_content: &str) -> Vec<String> {
    let mut primary_video: Option<String> = None;
    let mut default_audio: Option<String> = None;
    let mut fallback_audio: Option<String> = None;
    let mut first_sub: Option<String> = None;
    let mut is_stream_inf = false;

    for line in master_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("#EXT-X-STREAM-INF:") {
            is_stream_inf = true;
            continue;
        }
        if is_stream_inf && !trimmed.starts_with('#') {
            is_stream_inf = false;
            if primary_video.is_none() {
                let fname = extract_filename(trimmed);
                if is_safe_filename(&fname) && fname.ends_with(".m3u8") {
                    primary_video = Some(fname);
                }
            }
            continue;
        }
        if trimmed.starts_with("#EXT-X-MEDIA:") && trimmed.contains("URI=\"") {
            if let Some(caps) = URI_REGEX.captures(trimmed) {
                let fname = extract_filename(&caps[1]);
                if is_safe_filename(&fname) && fname.ends_with(".m3u8") {
                    if trimmed.contains("TYPE=AUDIO") {
                        if trimmed.contains("DEFAULT=YES") && default_audio.is_none() {
                            default_audio = Some(fname);
                        } else if fallback_audio.is_none() {
                            fallback_audio = Some(fname);
                        }
                    } else if trimmed.contains("TYPE=SUBTITLES") && first_sub.is_none() {
                        first_sub = Some(fname);
                    }
                }
            }
        }
    }

    let mut targets = Vec::new();
    for item in [primary_video, default_audio.or(fallback_audio), first_sub]
        .into_iter()
        .flatten()
    {
        if !targets.contains(&item) {
            targets.push(item);
        }
    }
    targets
}

pub fn process_sub_playlist(content: &str, sub_url: &Url) -> String {
    process_sub_playlist_for_server(content, sub_url, None)
}

pub fn process_sub_playlist_for_server(
    content: &str,
    sub_url: &Url,
    server: Option<usize>,
) -> String {
    process_sub_playlist_for_season_server(content, sub_url, None, server)
}

pub fn process_sub_playlist_for_season_server(
    content: &str,
    sub_url: &Url,
    season: Option<i32>,
    server: Option<usize>,
) -> String {
    let mut new_lines = Vec::new();
    for line in content.lines() {
        let stripped = line.trim();
        if stripped.is_empty() {
            new_lines.push(line.to_string());
            continue;
        }

        if stripped.starts_with('#') {
            if stripped.contains("URI=\"") {
                let rewritten = URI_REGEX.replace_all(line, |caps: &regex::Captures| {
                    let map_uri = &caps[1];
                    let clean = map_uri.split('?').next().unwrap_or(map_uri);
                    if clean.to_lowercase().ends_with(".vtt") {
                        let filename = extract_filename(map_uri);
                        if is_safe_filename(&filename) {
                            format!(
                                "URI=\"{}\"",
                                local_playlist_name_with_season(
                                    &format!("sub/{}", filename),
                                    season,
                                    server
                                )
                            )
                        } else {
                            caps[0].to_string()
                        }
                    } else if is_cdn_segment(map_uri) {
                        format!("URI=\"{}\"", map_uri)
                    } else {
                        let full = resolve_relative_url(sub_url, map_uri);
                        if is_cdn_segment(&full) {
                            format!("URI=\"{}\"", full)
                        } else {
                            format!(
                                "URI=\"/api/proxy/stream?url={}\"",
                                urlencoding::encode(&full)
                            )
                        }
                    }
                });
                new_lines.push(rewritten.to_string());
            } else {
                new_lines.push(line.to_string());
            }
        } else {
            let clean = stripped.split('?').next().unwrap_or(stripped);
            if clean.to_lowercase().ends_with(".vtt") {
                let filename = extract_filename(stripped);
                if is_safe_filename(&filename) {
                    new_lines.push(local_playlist_name_with_season(
                        &format!("sub/{}", filename),
                        season,
                        server,
                    ));
                }
            } else if is_cdn_segment(stripped) {
                new_lines.push(stripped.to_string());
            } else {
                let full = resolve_relative_url(sub_url, stripped);
                if is_cdn_segment(&full) {
                    new_lines.push(full);
                } else {
                    new_lines.push(format!(
                        "/api/proxy/stream?url={}",
                        urlencoding::encode(&full)
                    ));
                }
            }
        }
    }
    new_lines.join("\n")
}

/// Preserve `?ep=<ep>` on relative child playlist and subtitle URIs when `ep > 1` is passed via query string
/// on `/api/stream/:slug/master.m3u8?ep=2` (where `ep` is not embedded in the path).
fn append_ep_query_to_relative_playlist(content: &str, ep: Option<i32>) -> String {
    let Some(ep_val) = ep.filter(|&e| e > 1) else {
        return content.to_string();
    };

    let append_ep = |uri: &str| -> String {
        if uri.starts_with("http://")
            || uri.starts_with("https://")
            || uri.starts_with('/')
            || uri.contains("ep=")
        {
            uri.to_string()
        } else if uri.contains('?') {
            format!("{}&ep={}", uri, ep_val)
        } else {
            format!("{}?ep={}", uri, ep_val)
        }
    };

    content
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                line.to_string()
            } else if trimmed.starts_with('#') {
                if trimmed.contains("URI=\"") {
                    URI_REGEX
                        .replace_all(line, |caps: &regex::Captures| {
                            format!("URI=\"{}\"", append_ep(&caps[1]))
                        })
                        .to_string()
                } else {
                    line.to_string()
                }
            } else {
                append_ep(trimmed)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn handle_stream_master(
    State(state): State<AppState>,
    AxumPath(slug): AxumPath<String>,
    Query(params): Query<StreamParams>,
) -> Response {
    if !is_safe_filename(&slug) {
        return (StatusCode::BAD_REQUEST, "Invalid slug parameter").into_response();
    }

    let start = Instant::now();
    match state
        .playlist_cache
        .get_master_for_season_episode_server_with_source(
            &slug,
            params.ep,
            params.season,
            params.server,
            params.is_refresh(),
            Some(&state.db),
        )
        .await
    {
        Ok((content, cache_desc)) => {
            let adjusted = append_ep_query_to_relative_playlist(&content, params.ep);
            let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
            create_playlist_response_with_timing(
                adjusted,
                "application/vnd.apple.mpegurl; charset=utf-8",
                cache_desc,
                dur_ms,
            )
        }
        Err((code, msg)) => (code, msg).into_response(),
    }
}

pub async fn handle_stream_master_ep(
    State(state): State<AppState>,
    AxumPath((slug, ep)): AxumPath<(String, i32)>,
    Query(params): Query<StreamParams>,
) -> Response {
    if !is_safe_filename(&slug) || ep <= 0 {
        return (StatusCode::BAD_REQUEST, "Invalid slug or episode parameter").into_response();
    }

    let start = Instant::now();
    match state
        .playlist_cache
        .get_master_for_season_episode_server_with_source(
            &slug,
            Some(ep),
            params.season,
            params.server,
            params.is_refresh(),
            Some(&state.db),
        )
        .await
    {
        Ok((content, cache_desc)) => {
            let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
            create_playlist_response_with_timing(
                content,
                "application/vnd.apple.mpegurl; charset=utf-8",
                cache_desc,
                dur_ms,
            )
        }
        Err((code, msg)) => (code, msg).into_response(),
    }
}

pub async fn handle_stream_file(
    State(state): State<AppState>,
    AxumPath((slug, file)): AxumPath<(String, String)>,
    Query(params): Query<StreamParams>,
) -> Response {
    if !is_safe_filename(&slug) || !is_safe_filename(&file) {
        return (StatusCode::BAD_REQUEST, "Invalid slug or file parameter").into_response();
    }

    if file == "master.m3u8" {
        return handle_stream_master(State(state), AxumPath(slug), Query(params)).await;
    }

    let content_type = if file.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl; charset=utf-8"
    } else if file.ends_with(".vtt") {
        "text/vtt; charset=utf-8"
    } else {
        "application/octet-stream"
    };

    let start = Instant::now();
    match state
        .playlist_cache
        .get_file_for_season_episode_server_with_source(
            &slug,
            params.ep,
            params.season,
            params.server,
            &file,
            Some(&state.db),
        )
        .await
    {
        Ok((content, cache_desc)) => {
            let body = if file.ends_with(".m3u8") {
                append_ep_query_to_relative_playlist(&content, params.ep)
            } else {
                content
            };
            let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
            create_playlist_response_with_timing(body, content_type, cache_desc, dur_ms)
        }
        Err((code, msg)) => (code, msg).into_response(),
    }
}

pub async fn handle_stream_file_ep(
    State(state): State<AppState>,
    AxumPath((slug, ep, file)): AxumPath<(String, i32, String)>,
    Query(params): Query<StreamParams>,
) -> Response {
    if !is_safe_filename(&slug) || !is_safe_filename(&file) || ep <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            "Invalid slug, episode, or file parameter",
        )
            .into_response();
    }

    if file == "master.m3u8" {
        return handle_stream_master_ep(State(state), AxumPath((slug, ep)), Query(params)).await;
    }

    let content_type = if file.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl; charset=utf-8"
    } else if file.ends_with(".vtt") {
        "text/vtt; charset=utf-8"
    } else {
        "application/octet-stream"
    };

    let start = Instant::now();
    match state
        .playlist_cache
        .get_file_for_season_episode_server_with_source(
            &slug,
            Some(ep),
            params.season,
            params.server,
            &file,
            Some(&state.db),
        )
        .await
    {
        Ok((content, cache_desc)) => {
            let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
            create_playlist_response_with_timing(content, content_type, cache_desc, dur_ms)
        }
        Err((code, msg)) => (code, msg).into_response(),
    }
}

pub async fn handle_stream_sub(
    State(state): State<AppState>,
    AxumPath((slug, file)): AxumPath<(String, String)>,
    Query(params): Query<StreamParams>,
) -> Response {
    if !is_safe_filename(&slug) || !is_safe_filename(&file) {
        return (StatusCode::BAD_REQUEST, "Invalid slug or file parameter").into_response();
    }

    let start = Instant::now();
    match state
        .playlist_cache
        .get_sub_for_season_episode_server_with_source(
            &slug,
            params.ep,
            params.season,
            params.server,
            &file,
            Some(&state.db),
        )
        .await
    {
        Ok((content, cache_desc)) => {
            let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
            create_playlist_response_with_timing(
                content,
                "text/vtt; charset=utf-8",
                cache_desc,
                dur_ms,
            )
        }
        Err((code, msg)) => (code, msg).into_response(),
    }
}

pub async fn handle_stream_sub_ep(
    State(state): State<AppState>,
    AxumPath((slug, ep, file)): AxumPath<(String, i32, String)>,
    Query(params): Query<StreamParams>,
) -> Response {
    if !is_safe_filename(&slug) || !is_safe_filename(&file) || ep <= 0 {
        return (
            StatusCode::BAD_REQUEST,
            "Invalid slug, episode, or file parameter",
        )
            .into_response();
    }

    let start = Instant::now();
    match state
        .playlist_cache
        .get_sub_for_season_episode_server_with_source(
            &slug,
            Some(ep),
            params.season,
            params.server,
            &file,
            Some(&state.db),
        )
        .await
    {
        Ok((content, cache_desc)) => {
            let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
            create_playlist_response_with_timing(
                content,
                "text/vtt; charset=utf-8",
                cache_desc,
                dur_ms,
            )
        }
        Err((code, msg)) => (code, msg).into_response(),
    }
}

pub fn create_playlist_response(content: String, content_type: &'static str) -> Response {
    let mut resp = Response::new(Body::from(content));
    let headers_mut = resp.headers_mut();
    headers_mut.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(content_type),
    );
    headers_mut.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers_mut.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, HEAD, OPTIONS"),
    );
    headers_mut.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("*"),
    );
    headers_mut.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-store, must-revalidate"),
    );
    add_security_headers(headers_mut);
    resp
}

pub fn create_playlist_response_with_timing(
    content: String,
    content_type: &'static str,
    cache_desc: &str,
    dur_ms: f64,
) -> Response {
    let mut resp = create_playlist_response(content, content_type);
    let timing = format!("cache;desc=\"{}\";dur={:.2}", cache_desc, dur_ms);
    if let Ok(hv) = HeaderValue::from_str(&timing) {
        resp.headers_mut()
            .insert(header::HeaderName::from_static("server-timing"), hv);
    }
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_filename_and_base_slug() {
        assert_eq!(extract_filename("v0.m3u8"), "v0.m3u8");
        assert_eq!(extract_filename("/api/hls/TOKEN/a0.m3u8"), "a0.m3u8");
        assert_eq!(
            extract_filename("/api/hls/TOKEN/a0.m3u8?token=123"),
            "a0.m3u8"
        );
        assert_eq!(extract_filename("https://domain.com/hls/sub.vtt"), "sub.vtt");

        assert_eq!(extract_base_slug_from_cache_dir("interstellar"), "interstellar");
        assert_eq!(
            extract_base_slug_from_cache_dir("breaking-bad_ep2"),
            "breaking-bad"
        );
        assert_eq!(
            extract_base_slug_from_cache_dir("breaking-bad_ep2_srv1"),
            "breaking-bad"
        );
        assert_eq!(
            extract_base_slug_from_cache_dir("friends_s2_ep25_srv2"),
            "friends"
        );
        assert!(!slug_matches_cache_dir_name("dune-part-two", "dune"));
        assert!(slug_matches_cache_dir_name("dune_ep2", "dune"));
    }

    #[test]
    fn test_is_safe_filename() {
        assert!(is_safe_filename("master.m3u8"));
        assert!(is_safe_filename("light-to-the-night"));
        assert!(is_safe_filename("v0.m3u8"));
        assert!(is_safe_filename("a0.m3u8"));
        assert!(is_safe_filename("sub_01.vtt"));

        assert!(!is_safe_filename(""));
        assert!(!is_safe_filename("../etc/passwd"));
        assert!(!is_safe_filename("dir/file.m3u8"));
        assert!(!is_safe_filename("dir\\file.m3u8"));
    }

    #[test]
    fn test_parse_master_rewriting_and_unsafe_child_rejection() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Chi",URI="/api/hls/TOKEN123/a0.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Vi",URI="/api/hls/TOKEN123/s0.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080
/api/hls/TOKEN123/v.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360
/api/hls/TOKEN123/.metadata.json
"#;
        let base_url = Url::parse("https://fiml4k.fun/api/hls/TOKEN123/master.m3u8").unwrap();
        let (rewritten, subs) = parse_master_and_extract_subs(master, &base_url);

        assert!(rewritten.contains(r#"URI="a0.m3u8""#));
        assert!(rewritten.contains(r#"URI="s0.m3u8""#));
        assert!(rewritten.contains("\nv.m3u8"));
        assert!(!rewritten.contains(".metadata.json"));

        assert_eq!(subs.len(), 3);
        assert_eq!(subs[0].0, "a0.m3u8");
        assert_eq!(subs[0].1, "https://fiml4k.fun/api/hls/TOKEN123/a0.m3u8");
        assert_eq!(subs[1].0, "s0.m3u8");
        assert_eq!(subs[2].0, "v.m3u8");

        let (server_master, _) =
            parse_master_and_extract_subs_for_server(master, &base_url, Some(2));
        assert!(server_master.contains(r#"URI="a0.m3u8?server=2""#));
        assert!(server_master.contains("\nv.m3u8?server=2"));
    }

    #[test]
    fn test_process_sub_playlist_preserves_bytedance_cdn_and_proxies_non_cdn() {
        let sub = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MAP:URI="https://p19-ad-site-sign-sg.tiktokcdn.com/map.image?x-expires=1824367135"
#EXT-X-KEY:METHOD=AES-128,URI="/api/hls/TOKEN/enc.key"
#EXTINF:24.56,
https://p16-ad-site-sign-sg.tiktokcdn.com/chunk01.image?lk3s=6d71dd51&x-expires=1824366813
#EXTINF:10.0,
relative_segment.ts
"#;
        let sub_url = Url::parse("https://fiml4k.fun/api/hls/TOKEN/v.m3u8").unwrap();
        let processed = process_sub_playlist(sub, &sub_url);

        assert!(processed.contains(
            "https://p19-ad-site-sign-sg.tiktokcdn.com/map.image?x-expires=1824367135"
        ));
        assert!(processed.contains(
            "https://p16-ad-site-sign-sg.tiktokcdn.com/chunk01.image?lk3s=6d71dd51&x-expires=1824366813"
        ));
        assert!(processed.contains(
            r#"URI="/api/proxy/stream?url=https%3A%2F%2Ffiml4k.fun%2Fapi%2Fhls%2FTOKEN%2Fenc.key""#
        ));
        assert!(processed.contains(
            "/api/proxy/stream?url=https%3A%2F%2Ffiml4k.fun%2Fapi%2Fhls%2FTOKEN%2Frelative_segment.ts"
        ));
    }

    #[test]
    fn test_cache_slug_dir_isolation() {
        let cache = PlaylistCache::new("/tmp/test_cache");
        assert_eq!(
            cache.cache_slug_dir("breaking-bad", None),
            PathBuf::from("/tmp/test_cache/breaking-bad")
        );
        assert_eq!(
            cache.cache_slug_dir("breaking-bad", Some(1)),
            PathBuf::from("/tmp/test_cache/breaking-bad")
        );
        assert_eq!(
            cache.cache_slug_dir("breaking-bad", Some(2)),
            PathBuf::from("/tmp/test_cache/breaking-bad_ep2")
        );
        assert_eq!(
            cache.master_path_for_ep("breaking-bad", Some(2)),
            PathBuf::from("/tmp/test_cache/breaking-bad_ep2/master.m3u8")
        );
        assert_eq!(
            cache.file_path_for_ep("breaking-bad", Some(2), "v0.m3u8"),
            PathBuf::from("/tmp/test_cache/breaking-bad_ep2/v0.m3u8")
        );
        assert_eq!(
            cache.cache_slug_dir_with_server("breaking-bad", None, Some(0)),
            PathBuf::from("/tmp/test_cache/breaking-bad")
        );
        assert_eq!(
            cache.cache_slug_dir_with_server("breaking-bad", None, Some(1)),
            PathBuf::from("/tmp/test_cache/breaking-bad_srv1")
        );
        assert_eq!(
            cache.cache_slug_dir_with_server("breaking-bad", Some(2), Some(1)),
            PathBuf::from("/tmp/test_cache/breaking-bad_ep2_srv1")
        );
        assert_eq!(
            cache.master_path_for_ep_server("breaking-bad", Some(2), Some(1)),
            PathBuf::from("/tmp/test_cache/breaking-bad_ep2_srv1/master.m3u8")
        );
        assert_eq!(
            cache.cache_slug_dir_with_season_server("friends", Some(5), Some(1), None),
            PathBuf::from("/tmp/test_cache/friends_ep5")
        );
        assert_eq!(
            cache.cache_slug_dir_with_season_server("friends", Some(1), Some(2), None),
            PathBuf::from("/tmp/test_cache/friends_s2_ep1")
        );
        assert_eq!(
            cache.cache_slug_dir_with_season_server("friends", Some(25), Some(2), None),
            PathBuf::from("/tmp/test_cache/friends_s2_ep25")
        );
        assert_eq!(
            cache.master_path_for_season_ep_server("friends", Some(25), Some(2), None),
            PathBuf::from("/tmp/test_cache/friends_s2_ep25/master.m3u8")
        );
        assert_eq!(
            cache.file_path_for_season_ep_server("friends", Some(25), Some(2), None, "v0.m3u8"),
            PathBuf::from("/tmp/test_cache/friends_s2_ep25/v0.m3u8")
        );
        assert_eq!(
            cache.cache_slug_dir_with_season_server("friends", Some(25), Some(2), Some(2)),
            PathBuf::from("/tmp/test_cache/friends_s2_ep25_srv2")
        );
    }

    #[test]
    fn test_parse_master_and_process_sub_with_season() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Vi",URI="/api/hls/TOKEN123/s0.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080
/api/hls/TOKEN123/v0.m3u8
"#;
        let base_url = Url::parse("https://fiml4k.fun/api/hls/TOKEN123/master.m3u8").unwrap();

        let (season2_master, _) =
            parse_master_and_extract_subs_for_season_server(master, &base_url, Some(2), None);
        assert!(season2_master.contains(r#"URI="s0.m3u8?season=2""#));
        assert!(season2_master.contains("\nv0.m3u8?season=2"));

        let (season2_srv1_master, _) =
            parse_master_and_extract_subs_for_season_server(master, &base_url, Some(2), Some(1));
        assert!(season2_srv1_master.contains(r#"URI="s0.m3u8?season=2&server=1""#));
        assert!(season2_srv1_master.contains("\nv0.m3u8?season=2&server=1"));

        let (season1_master, _) =
            parse_master_and_extract_subs_for_season_server(master, &base_url, Some(1), None);
        assert!(season1_master.contains(r#"URI="s0.m3u8""#));
        assert!(season1_master.contains("\nv0.m3u8"));

        let sub = r#"#EXTM3U
#EXTINF:30.0,
vietnamese_sub.vtt
"#;
        let sub_url = Url::parse("https://fiml4k.fun/api/hls/TOKEN123/s0.m3u8").unwrap();
        let processed = process_sub_playlist_for_season_server(sub, &sub_url, Some(2), None);
        assert!(processed.contains("sub/vietnamese_sub.vtt?season=2"));
    }

    #[test]
    fn test_extract_expiration_timestamp() {
        let url_with_exp = "https://film4k.net/api/hls/master.m3u8?x-expires=1789000000";
        assert_eq!(extract_expiration_timestamp("", url_with_exp), Some(1789000000));

        let url_with_alt_exp = "https://film4k.net/api/hls/master.m3u8?expires=1789111111";
        assert_eq!(
            extract_expiration_timestamp("", url_with_alt_exp),
            Some(1789111111)
        );

        let m3u8_body =
            "#EXTM3U\n#EXTINF:10.0,\nhttps://cdn.example.com/seg.ts?x-expires=1789222222&key=val\n";
        assert_eq!(
            extract_expiration_timestamp(m3u8_body, "https://film4k.net/master.m3u8"),
            Some(1789222222)
        );

        let m3u8_body_alt =
            "#EXTM3U\n#EXTINF:10.0,\nhttps://cdn.example.com/seg.ts?expires=1789333333&key=val\n";
        assert_eq!(
            extract_expiration_timestamp(m3u8_body_alt, "https://film4k.net/master.m3u8"),
            Some(1789333333)
        );

        let m3u8_quoted =
            "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.example.com/key?expires=1789444444&id=1\"\n";
        assert_eq!(
            extract_expiration_timestamp(m3u8_quoted, "https://film4k.net/master.m3u8"),
            Some(1789444444)
        );

        let duplicate = "https://film4k.net/master.m3u8?expires=1789444444&expires=1789000001";
        assert_eq!(extract_expiration_timestamp("", duplicate), Some(1789000001));
        let encoded = "#EXT-X-MAP:URI=\"https://film4k.net/map.mp4?next=1%26x-expires%3D1789000002\"";
        assert_eq!(extract_expiration_timestamp(encoded, duplicate), Some(1789000001));
        assert_eq!(extract_expiration_timestamp(encoded, ""), Some(1789000002));
        let double_encoded = "https://film4k.net/x?next=x%252Dexpires%253D1789000003";
        assert_eq!(
            extract_expiration_timestamp("", double_encoded),
            Some(1789000003)
        );

        let no_exp = "https://film4k.net/api/hls/master.m3u8";
        assert_eq!(extract_expiration_timestamp("#EXTM3U\n", no_exp), None);
    }

    #[tokio::test]
    async fn test_episode_greater_than_one_never_falls_back_to_episode_one() {
        let db = Database::new_in_memory().unwrap();
        let cache = PlaylistCache::new("/tmp/test_cache_never_fallback");

        let res = cache
            .crawl_and_cache_for_episode("breaking-bad", Some(99), Some(&db))
            .await;

        assert!(res.is_err());
        let (status, msg) = res.unwrap_err();
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(msg, "Episode 99 for slug 'breaking-bad' is not available");
    }

    #[tokio::test]
    async fn test_legacy_cache_without_metadata_backfill_and_expiry() {
        let temp_dir = std::env::temp_dir().join(format!(
            "test_cache_legacy_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = PlaylistCache::new(&temp_dir);
        let slug = "test-movie";
        let slug_dir = cache.cache_slug_dir(slug, None);
        tokio::fs::create_dir_all(&slug_dir).await.unwrap();

        let future_exp = 2100000000u64;
        let master_content = format!(
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2000000\nhttps://cdn.example.com/v0.m3u8?x-expires={}\n",
            future_exp
        );
        tokio::fs::write(cache.master_path(slug), &master_content)
            .await
            .unwrap();

        let meta_path = slug_dir.join(".metadata.json");
        assert!(!meta_path.exists());

        let result = cache.get_master(slug, false, None).await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), master_content);

        assert!(meta_path.exists());
        let meta_str = tokio::fs::read_to_string(&meta_path).await.unwrap();
        let meta_json: serde_json::Value = serde_json::from_str(&meta_str).unwrap();
        let expires_at = meta_json.get("expires_at").and_then(|v| v.as_u64()).unwrap();
        assert!(expires_at < future_exp);
        assert!(
            expires_at
                <= meta_json
                    .get("cached_at")
                    .and_then(|v| v.as_u64())
                    .unwrap()
                    + MAX_CACHE_AGE_SECS
        );

        let _ = tokio::fs::remove_dir_all(&temp_dir).await;
    }

    #[tokio::test]
    async fn test_existing_metadata_null_expires_at_ttl_expiry_and_disk_cleanup() {
        let temp_dir = std::env::temp_dir().join(format!(
            "test_cache_null_exp_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = PlaylistCache::new(&temp_dir);
        let slug = "null-exp-movie";
        let slug_dir = cache.cache_slug_dir(slug, None);
        tokio::fs::create_dir_all(&slug_dir).await.unwrap();

        let master_content = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\nv0.m3u8\n";
        tokio::fs::write(cache.master_path(slug), master_content)
            .await
            .unwrap();

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();

        let fresh_meta = serde_json::json!({
            "cached_at": now.saturating_sub(1800),
            "expires_at": serde_json::Value::Null,
            "source_url": "https://fiml4k.fun/api/stream.m3u8"
        });
        let meta_path = slug_dir.join(".metadata.json");
        tokio::fs::write(&meta_path, fresh_meta.to_string())
            .await
            .unwrap();

        let fresh_res = cache.get_master(slug, false, None).await;
        assert!(fresh_res.is_ok());
        assert_eq!(fresh_res.unwrap(), master_content);

        let expired_meta = serde_json::json!({
            "cached_at": now.saturating_sub(5 * 3600),
            "expires_at": serde_json::Value::Null,
            "source_url": "https://fiml4k.fun/api/stream.m3u8"
        });
        tokio::fs::write(&meta_path, expired_meta.to_string())
            .await
            .unwrap();
        // Simulate cold RAM read after on-disk metadata expiry
        cache.clear_memory_slug(slug);

        let expired_res = cache.get_master(slug, false, None).await;
        assert!(expired_res.is_err());

        // Disk cleanup evicts expired directory
        let removed = cache.cleanup_expired_disk_cache().await;
        assert_eq!(removed, 1);
        assert!(!slug_dir.exists());

        let _ = tokio::fs::remove_dir_all(&temp_dir).await;
    }

    #[test]
    fn test_process_sub_playlist_rewrites_vtt_subtitles() {
        let sub = r#"#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:30
#EXTINF:30.000,
https://fiml4k.fun/api/subs/vietnamese_123.vtt
#EXTINF:30.000,
/api/subs/english_456.vtt?token=xyz
#EXTINF:30.000,
relative_789.vtt
#EXT-X-MAP:URI="https://fiml4k.fun/api/subs/map_sub.vtt"
"#;
        let sub_url = Url::parse("https://fiml4k.fun/api/hls/TOKEN/s0.m3u8").unwrap();
        let processed = process_sub_playlist(sub, &sub_url);

        assert!(processed.contains("sub/vietnamese_123.vtt"));
        assert!(processed.contains("sub/english_456.vtt"));
        assert!(processed.contains("sub/relative_789.vtt"));
        assert!(processed.contains(r#"URI="sub/map_sub.vtt""#));
    }

    #[tokio::test]
    async fn test_get_sub_for_episode_cached_disk_and_non_db_rejection() {
        let temp_dir = std::env::temp_dir().join(format!(
            "test_cache_sub_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = PlaylistCache::new(&temp_dir);
        let slug = "my-movie";

        let sub_dir = cache.cache_slug_dir(slug, None).join("sub");
        tokio::fs::create_dir_all(&sub_dir).await.unwrap();
        let vtt_content = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nHello World\n";
        tokio::fs::write(sub_dir.join("sub_vi.vtt"), vtt_content)
            .await
            .unwrap();

        let res = cache.get_sub_for_episode(slug, None, "sub_vi.vtt").await;
        assert!(res.is_ok());
        assert_eq!(res.unwrap(), vtt_content);

        let ep2_sub_dir = cache.cache_slug_dir(slug, Some(2)).join("sub");
        tokio::fs::create_dir_all(&ep2_sub_dir).await.unwrap();
        let ep2_vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nEpisode 2 Sub\n";
        tokio::fs::write(ep2_sub_dir.join("ep2_sub.vtt"), ep2_vtt)
            .await
            .unwrap();

        let res_ep2 = cache
            .get_sub_for_episode(slug, Some(2), "ep2_sub.vtt")
            .await;
        assert!(res_ep2.is_ok());
        assert_eq!(res_ep2.unwrap(), ep2_vtt);

        // Non-existent movie in DB fails closed with 404 before creating cache directories
        let db = Database::new_in_memory().unwrap();
        let miss = cache
            .get_sub_for_season_episode_server_with_db(
                "missing-slug",
                Some(5),
                Some(2),
                Some(3),
                "sub_vi.vtt",
                Some(&db),
            )
            .await;
        assert_eq!(miss.unwrap_err().0, StatusCode::NOT_FOUND);
        assert!(
            !cache
                .cache_slug_dir_with_season_server("missing-slug", Some(5), Some(2), Some(3))
                .exists()
        );

        let _ = tokio::fs::remove_dir_all(&temp_dir).await;
    }

    #[tokio::test]
    async fn test_ram_playlist_cache_prewarm_and_invalidation() {
        let temp_dir = std::env::temp_dir().join(format!(
            "test_ram_cache_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache = PlaylistCache::new(&temp_dir);
        let slug = "ram-test-movie";
        let slug_dir = cache.cache_slug_dir(slug, None);
        tokio::fs::create_dir_all(&slug_dir).await.unwrap();

        let master = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"EN\",DEFAULT=YES,URI=\"a0.m3u8\"\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"sub\",NAME=\"VI\",URI=\"s0.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=8000000\nv0.m3u8\n";
        let v0 = "#EXTM3U\n#EXTINF:6.0,\nhttps://cdn.tiktokcdn.com/seg1.image\n";
        let a0 = "#EXTM3U\n#EXTINF:6.0,\nhttps://cdn.tiktokcdn.com/aud1.image\n";
        let s0 = "#EXTM3U\n#EXTINF:6.0,\nsub/vi.vtt\n";

        tokio::fs::write(slug_dir.join("master.m3u8"), master).await.unwrap();
        tokio::fs::write(slug_dir.join("v0.m3u8"), v0).await.unwrap();
        tokio::fs::write(slug_dir.join("a0.m3u8"), a0).await.unwrap();
        tokio::fs::write(slug_dir.join("s0.m3u8"), s0).await.unwrap();

        let res = cache.get_master(slug, false, None).await.unwrap();
        assert_eq!(res, master);

        // Give spawned pre-warm task a short window to populate primary v0/a0/s0 into RAM
        for _ in 0..20 {
            if cache
                .get_memory(&memory_cache_key(slug, None, None, None, "v0.m3u8"))
                .is_some()
                && cache
                    .get_memory(&memory_cache_key(slug, None, None, None, "a0.m3u8"))
                    .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // Delete disk files to prove subsequent master + sub-playlist hits serve directly from RAM
        tokio::fs::remove_dir_all(&slug_dir).await.unwrap();

        assert_eq!(cache.get_master(slug, false, None).await.unwrap(), master);
        assert_eq!(cache.get_file(slug, "v0.m3u8", None).await.unwrap(), v0);
        assert_eq!(cache.get_file(slug, "a0.m3u8", None).await.unwrap(), a0);

        // Invalidation clears RAM too
        cache.clear_slug_all(slug).await.unwrap();
        assert_eq!(cache.memory_cache_stats().0, 0);
        assert!(cache.get_file(slug, "v0.m3u8", None).await.is_err());

        let _ = tokio::fs::remove_dir_all(&temp_dir).await;
    }

    #[test]
    fn test_select_priority_child_playlists_keeps_all_videos_when_over_100_audio_sub_tracks() {
        let mut master = String::from("#EXTM3U\n#EXT-X-VERSION:7\n");
        let mut all_subs = Vec::new();

        for i in 0..48 {
            let (name, lang, default) = match i {
                0 => ("Spanish", "spa", "YES"),
                15 => ("Vietnamese", "vie", "NO"),
                31 => ("English", "eng", "NO"),
                _ => ("Other", "und", "NO"),
            };
            let fname = format!("a{}.m3u8", i);
            master.push_str(&format!(
                "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"{}\",LANGUAGE=\"{}\",DEFAULT={},URI=\"{}\"\n",
                name, lang, default, fname
            ));
            all_subs.push((
                fname.clone(),
                format!("https://fiml4k.fun/api/hls/TOK/{}", fname),
            ));
        }

        for i in 0..66 {
            let (name, lang) = match i {
                40 => ("English", "eng"),
                52 => ("Vietnamese", "vie"),
                _ => ("OtherSub", "und"),
            };
            let fname = format!("s{}.m3u8", i);
            master.push_str(&format!(
                "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"sub\",NAME=\"{}\",LANGUAGE=\"{}\",DEFAULT=NO,URI=\"{}\"\n",
                name, lang, fname
            ));
            all_subs.push((
                fname.clone(),
                format!("https://fiml4k.fun/api/hls/TOK/{}", fname),
            ));
        }

        for v in ["v.m3u8", "v874.m3u8", "v1744.m3u8"] {
            master.push_str(&format!(
                "#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=1920x874,AUDIO=\"aud\",SUBTITLES=\"sub\"\n{}\n",
                v
            ));
            all_subs.push((v.to_string(), format!("https://fiml4k.fun/api/hls/TOK/{}", v)));
        }

        let selected = select_priority_child_playlists(&master, &all_subs, 16);
        let names: HashSet<&str> = selected.iter().map(|(n, _)| n.as_str()).collect();

        assert_eq!(selected.len(), 16);
        assert!(names.contains("v.m3u8"));
        assert!(names.contains("v874.m3u8"));
        assert!(names.contains("v1744.m3u8"));
        assert!(names.contains("a0.m3u8"));
        assert!(names.contains("a15.m3u8"));
        assert!(names.contains("a31.m3u8"));
        assert!(names.contains("s52.m3u8"));
        assert!(names.contains("s40.m3u8"));
    }

    #[test]
    fn test_filter_master_keeps_only_vietnamese_audio_and_subs_and_drops_empty_ec3_group() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English (Stereo)",LANGUAGE="eng",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Lac-Phi - FILM4K.PL",LANGUAGE="vie",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="s66.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud-ec3",NAME="English (6ch EAC3)",LANGUAGE="eng",CHANNELS="6",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="English",LANGUAGE="eng",DEFAULT=NO,AUTOSELECT=NO,URI="s0.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Vietnamese",LANGUAGE="vie",DEFAULT=NO,AUTOSELECT=NO,URI="s10.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Latvian",LANGUAGE="lav",DEFAULT=NO,AUTOSELECT=NO,URI="s62.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=7056198,RESOLUTION=3840x1746,CODECS="hev1.2.4.L150.B0,mp4a.40.2",AUDIO="aud",SUBTITLES="sub"
v.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=7056198,RESOLUTION=3840x1746,CODECS="hev1.2.4.L150.B0,ec-3",AUDIO="aud-ec3",SUBTITLES="sub"
v.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2977054,RESOLUTION=1920x874,CODECS="hev1.2.4.L120.B0,mp4a.40.2",AUDIO="aud",SUBTITLES="sub"
v874.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2977054,RESOLUTION=1920x874,CODECS="hev1.2.4.L120.B0,ec-3",AUDIO="aud-ec3",SUBTITLES="sub"
v874.m3u8
"#;
        let filtered = filter_master_playlist_vietnamese_only(master);
        assert_eq!(filtered.matches("TYPE=AUDIO").count(), 2);
        assert!(filtered.contains("NAME=\"English (Stereo)\""));
        assert!(filtered.contains("DEFAULT=YES,AUTOSELECT=YES,URI=\"a1.m3u8\""));
        assert!(filtered.contains("NAME=\"Lac-Phi - FILM4K.PL\""));
        assert!(filtered.contains("DEFAULT=NO,AUTOSELECT=YES,URI=\"s66.m3u8\""));
        assert!(!filtered.contains("aud-ec3"));
        assert_eq!(filtered.matches("TYPE=SUBTITLES").count(), 1);
        assert!(filtered.contains("NAME=\"Vietnamese\""));
        assert!(!filtered.contains("Latvian"));
        assert_eq!(filtered.matches("#EXT-X-STREAM-INF:").count(), 2);
        assert!(filtered.contains("v.m3u8"));
        assert!(filtered.contains("v874.m3u8"));
        // Idempotency
        assert_eq!(filter_master_playlist_vietnamese_only(&filtered), filtered);
    }

    #[test]
    fn test_filter_master_keeps_both_groups_when_vi_exists_in_both() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English (Stereo)",LANGUAGE="eng",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Vietnamese (Stereo)",LANGUAGE="vie",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a3.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud-ec3",NAME="English (6ch EAC3)",LANGUAGE="eng",CHANNELS="6",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud-ec3",NAME="Vietnamese (6ch EAC3)",LANGUAGE="vie",CHANNELS="6",DEFAULT=NO,AUTOSELECT=NO,URI="a2.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="English",LANGUAGE="eng",DEFAULT=NO,AUTOSELECT=NO,URI="s0.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Vietnamese",LANGUAGE="vie",DEFAULT=NO,AUTOSELECT=NO,URI="s1.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=7913978,RESOLUTION=1920x1080,AUDIO="aud",SUBTITLES="sub"
v.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=7913978,RESOLUTION=1920x1080,AUDIO="aud-ec3",SUBTITLES="sub"
v.m3u8
"#;
        let filtered = filter_master_playlist_vietnamese_only(master);
        assert_eq!(filtered.matches("TYPE=AUDIO").count(), 4);
        assert!(filtered.contains("DEFAULT=YES,AUTOSELECT=YES,URI=\"a1.m3u8\""));
        assert!(filtered.contains("DEFAULT=NO,AUTOSELECT=YES,URI=\"a3.m3u8\""));
        assert!(filtered.contains("DEFAULT=YES,AUTOSELECT=YES,URI=\"a0.m3u8\""));
        assert!(filtered.contains("DEFAULT=NO,AUTOSELECT=YES,URI=\"a2.m3u8\""));
        assert_eq!(filtered.matches("TYPE=SUBTITLES").count(), 1);
        assert!(filtered.contains("s1.m3u8"));
        assert!(!filtered.contains("s0.m3u8"));
        assert_eq!(filtered.matches("#EXT-X-STREAM-INF:").count(), 2);
    }

    #[test]
    fn test_filter_master_preserves_single_fallback_audio_when_no_vi_audio() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Spanish",LANGUAGE="spa",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Czech",LANGUAGE="cze",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a3.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English (Stereo)",LANGUAGE="eng",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a51.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Spanish",LANGUAGE="spa",DEFAULT=NO,AUTOSELECT=NO,URI="s0.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Vietnamese",LANGUAGE="vie",DEFAULT=NO,AUTOSELECT=NO,URI="s25.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=2978465,RESOLUTION=1920x874,AUDIO="aud",SUBTITLES="sub"
v874.m3u8
"#;
        let filtered =
            filter_master_playlist_vietnamese_only_with_country(master, Some("Âu Mỹ"));
        assert_eq!(filtered.matches("TYPE=AUDIO").count(), 1);
        assert!(filtered.contains("a51.m3u8"));
        assert!(filtered.contains("DEFAULT=YES,AUTOSELECT=YES,URI=\"a51.m3u8\""));
        assert!(!filtered.contains("a0.m3u8"));
        assert!(!filtered.contains("a3.m3u8"));
        assert_eq!(filtered.matches("TYPE=SUBTITLES").count(), 1);
        assert!(filtered.contains("s25.m3u8"));
        assert!(filtered.contains("SUBTITLES=\"sub\""));
    }

    #[test]
    fn test_filter_master_preserves_non_english_default_audio_and_strips_empty_sub_group() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Korean",LANGUAGE="kor",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Japanese",LANGUAGE="jpn",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="English",LANGUAGE="eng",DEFAULT=NO,AUTOSELECT=NO,URI="s0.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO="aud",SUBTITLES="sub"
v.m3u8
"#;
        let filtered = filter_master_playlist_vietnamese_only(master);
        assert_eq!(filtered.matches("TYPE=AUDIO").count(), 1);
        assert!(filtered.contains("a0.m3u8"));
        assert!(!filtered.contains("a1.m3u8"));
        assert_eq!(filtered.matches("TYPE=SUBTITLES").count(), 0);
        assert!(!filtered.contains("SUBTITLES="));
        assert!(filtered.contains("AUDIO=\"aud\""));
        assert!(filtered.contains("v.m3u8"));
    }

    #[test]
    fn test_filter_master_detects_nfd_vietnamese_and_und_dub_names() {
        let master = "#EXTM3U\n\
#EXT-X-VERSION:7\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"Thuy\u{00ea}\u{0301}t minh (Thu Hi\u{1ec1}n)\",LANGUAGE=\"und\",CHANNELS=\"2\",DEFAULT=NO,AUTOSELECT=YES,URI=\"a1.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"ADT (Stereo)\",LANGUAGE=\"vie\",CHANNELS=\"2\",DEFAULT=NO,AUTOSELECT=YES,URI=\"a2.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"VAV (Stereo)\",LANGUAGE=\"vie\",CHANNELS=\"2\",DEFAULT=NO,AUTOSELECT=YES,URI=\"a3.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"3cTWeB @ 3ChangTrai.com\",LANGUAGE=\"vie\",CHANNELS=\"2\",DEFAULT=NO,AUTOSELECT=YES,URI=\"a4.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"Lac-Phi - FILM4K.PL\",LANGUAGE=\"vie\",CHANNELS=\"2\",DEFAULT=NO,AUTOSELECT=YES,URI=\"s66.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English [Original]\",LANGUAGE=\"eng\",CHANNELS=\"2\",DEFAULT=NO,AUTOSELECT=YES,URI=\"a0.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"Lithuanian (LT)\",LANGUAGE=\"lit\",CHANNELS=\"2\",DEFAULT=YES,AUTOSELECT=YES,URI=\"a5.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"Latvian\",LANGUAGE=\"lav\",CHANNELS=\"2\",DEFAULT=NO,AUTOSELECT=YES,URI=\"a6.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO=\"aud\"\n\
v.m3u8\n";
        let filtered = filter_master_playlist_vietnamese_only(master);
        assert_eq!(filtered.matches("TYPE=AUDIO").count(), 6);
        assert!(filtered.contains("a1.m3u8"));
        assert!(filtered.contains("a2.m3u8"));
        assert!(filtered.contains("a3.m3u8"));
        assert!(filtered.contains("a4.m3u8"));
        assert!(filtered.contains("s66.m3u8"));
        assert!(filtered.contains("a0.m3u8"));
        assert!(!filtered.contains("Lithuanian"));
        assert!(!filtered.contains("Latvian"));
    }

    #[test]
    fn test_filter_master_vietnamese_original_does_not_keep_foreign_dub() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Vietnamese [Original] (Stereo)",LANGUAGE="vie",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English (Dub)",LANGUAGE="eng",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO="aud"
v.m3u8
"#;
        let filtered = filter_master_playlist_vietnamese_only(master);
        assert_eq!(filtered.matches("TYPE=AUDIO").count(), 1);
        assert!(filtered.contains("a0.m3u8"));
        assert!(!filtered.contains("a1.m3u8"));
    }

    #[test]
    fn test_filter_master_prefers_original_tag_over_english_dub_when_no_vi_audio() {
        let master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English (Dub)",LANGUAGE="eng",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Korean [Original]",LANGUAGE="kor",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO="aud"
v.m3u8
"#;
        let filtered = filter_master_playlist_vietnamese_only(master);
        assert_eq!(filtered.matches("TYPE=AUDIO").count(), 1);
        assert!(filtered.contains("a1.m3u8"));
        assert!(!filtered.contains("a0.m3u8"));
    }

    #[test]
    fn test_filter_master_preserves_korean_japanese_cantonese_original_over_english_dub() {
        // 1. Korean movie (spooky-in-love shape): keeps kor/한국어 (DEFAULT=YES) + vie/Vietnamese (DEFAULT=NO)
        let kr_master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="한국어",LANGUAGE="kor",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="한국어 [Descriptive]",LANGUAGE="kor",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English",LANGUAGE="eng",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a2.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Vietnamese",LANGUAGE="vie",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a3.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO="aud"
v.m3u8
"#;
        let kr_filtered =
            filter_master_playlist_vietnamese_only_with_country(kr_master, Some("Hàn Quốc"));
        assert_eq!(kr_filtered.matches("TYPE=AUDIO").count(), 2);
        assert!(kr_filtered.contains("DEFAULT=YES,AUTOSELECT=YES,URI=\"a0.m3u8\""));
        assert!(kr_filtered.contains("DEFAULT=NO,AUTOSELECT=YES,URI=\"a3.m3u8\""));
        assert!(!kr_filtered.contains("Descriptive"));
        assert!(!kr_filtered.contains("English"));

        // 2. Japanese movie (s-x shape): [Gốc] beats English DEFAULT=YES
        let jp_master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Tiếng Anh (Stereo)",LANGUAGE="eng",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Tiếng Nhật [Gốc] (Stereo)",LANGUAGE="jpn",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO="aud"
v.m3u8
"#;
        let jp_filtered =
            filter_master_playlist_vietnamese_only_with_country(jp_master, Some("Nhật Bản"));
        assert_eq!(jp_filtered.matches("TYPE=AUDIO").count(), 1);
        assert!(jp_filtered.contains("DEFAULT=YES,AUTOSELECT=YES,URI=\"a1.m3u8\""));
        assert!(!jp_filtered.contains("a0.m3u8"));

        // 3. Hong Kong movie (mr-vampire shape): Cantonese original DEFAULT=YES + Vietnamese DEFAULT=NO
        let hk_master = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Vietnamese AC-3",LANGUAGE="vie",CHANNELS="2",DEFAULT=YES,AUTOSELECT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="粤语（Cantonese）",LANGUAGE="chi",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a1.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="国语（Mandarin）",LANGUAGE="chi",CHANNELS="2",DEFAULT=NO,AUTOSELECT=YES,URI="a2.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1920x1080,AUDIO="aud"
v.m3u8
"#;
        let hk_filtered =
            filter_master_playlist_vietnamese_only_with_country(hk_master, Some("Hồng Kông"));
        assert_eq!(hk_filtered.matches("TYPE=AUDIO").count(), 2);
        assert!(hk_filtered.contains("DEFAULT=YES,AUTOSELECT=YES,URI=\"a1.m3u8\""));
        assert!(hk_filtered.contains("DEFAULT=NO,AUTOSELECT=YES,URI=\"a0.m3u8\""));
        assert!(!hk_filtered.contains("Mandarin"));
    }
}
