use anyhow::Context;
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, MutexGuard,
};
use tokio::sync::Semaphore;
use tracing::{info, warn};

use crate::models::{
    AudioTrack, Episode, HomeResponse, Movie, MovieSummary, MoviesQuery, ServerSource, Source,
    SubtitleTrack,
};

type AdminLogRow = (i64, String, String, String);

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn sanitize_proxy_field(opt: Option<String>, clean_hls: &str) -> Option<String> {
    match opt {
        Some(ref p) if p.contains("secret.dangducminh.io.vn") => {
            if clean_hls.trim().is_empty() {
                let raw = crate::proxy::extract_raw_url_from_proxy(p);
                if raw.trim().is_empty() {
                    None
                } else {
                    Some(crate::proxy::build_proxy_stream_url(&raw))
                }
            } else {
                Some(crate::proxy::build_proxy_stream_url(clean_hls))
            }
        }
        other => other,
    }
}

fn genre_name_for_slug(value: &str) -> Option<&'static str> {
    match value {
        "hanh-dong" => Some("Hành Động"),
        "tinh-cam" => Some("Tình Cảm"),
        "co-trang" => Some("Cổ Trang"),
        "tam-ly" => Some("Tâm Lý"),
        "phim-hai" => Some("Hài Hước"),
        "hoat-hinh" | "anime" => Some("Hoạt Hình"),
        "phieu-luu" => Some("Phiêu Lưu"),
        "khoa-hoc-vien-tuong" => Some("Khoa Học Viễn Tưởng"),
        "kinh-di" => Some("Kinh Dị"),
        "hinh-su" => Some("Hình Sự"),
        "bi-an" => Some("Bí Ẩn"),
        "chien-tranh" => Some("Chiến Tranh"),
        "tai-lieu" => Some("Tài Liệu"),
        "gia-dinh" => Some("Gia Đình"),
        "gia-tuong" => Some("Giả Tưởng"),
        "lich-su" => Some("Lịch Sử"),
        "gay-can" => Some("Gay Cấn"),
        "lang-man" => Some("Lãng Mạn"),
        "chinh-kich" => Some("Chính Kịch"),
        _ => None,
    }
}

fn country_names_for_slug(value: &str) -> &'static [&'static str] {
    match value {
        "han-quoc" => &["Hàn Quốc", "South Korea", "Korea"],
        "trung-quoc" => &["Trung Quốc", "China"],
        "my" | "au-my" => &["Âu Mỹ", "Mỹ", "United States", "US", "USA"],
        "nhat-ban" => &["Nhật Bản", "Japan"],
        "viet-nam" => &["Việt Nam", "Vietnam"],
        "thai-lan" => &["Thái Lan", "Thailand"],
        "hong-kong" => &["Hồng Kông", "Hong Kong"],
        "dai-loan" => &["Đài Loan", "Taiwan"],
        "anh" => &["Anh", "United Kingdom", "UK"],
        "phap" => &["Pháp", "France"],
        "duc" => &["Đức", "Germany"],
        "an-do" => &["Ấn Độ", "India"],
        _ => &[],
    }
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    readers: Arc<Vec<Mutex<Connection>>>,
    next_reader: Arc<AtomicUsize>,
    db_path: Option<PathBuf>,
}

impl Database {
    /// Run synchronous SQLite write work on the blocking pool with bounded concurrency.
    pub async fn run_blocking<T, F>(&self, operation: F) -> anyhow::Result<T>
    where
        T: Send + 'static,
        F: FnOnce() -> anyhow::Result<T> + Send + 'static,
    {
        static DB_WRITE_SLOTS: std::sync::OnceLock<Arc<Semaphore>> = std::sync::OnceLock::new();
        let slots = DB_WRITE_SLOTS
            .get_or_init(|| Arc::new(Semaphore::new(4)))
            .clone();
        let permit = slots
            .acquire_owned()
            .await
            .context("database blocking queue closed")?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation()
        })
        .await
        .context("database blocking task failed")?
    }

    /// Run synchronous SQLite read work on a separate 16-slot blocking pool so Tokio workers never stall.
    pub async fn run_read_blocking<T, F>(&self, operation: F) -> anyhow::Result<T>
    where
        T: Send + 'static,
        F: FnOnce() -> anyhow::Result<T> + Send + 'static,
    {
        static DB_READ_SLOTS: std::sync::OnceLock<Arc<Semaphore>> = std::sync::OnceLock::new();
        let slots = DB_READ_SLOTS
            .get_or_init(|| Arc::new(Semaphore::new(16)))
            .clone();
        let permit = slots
            .acquire_owned()
            .await
            .context("database read blocking queue closed")?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            operation()
        })
        .await
        .context("database read blocking task failed")?
    }

    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    pub fn new<P: AsRef<Path>>(path: P) -> anyhow::Result<Self> {
        let p = path.as_ref();
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(p)?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON; PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY; PRAGMA mmap_size = 134217728;",
        )?;
        let mut db = Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(Vec::new()),
            next_reader: Arc::new(AtomicUsize::new(0)),
            db_path: Some(p.to_path_buf()),
        };
        db.init_tables()?;
        let mut readers = Vec::with_capacity(4);
        for _ in 0..4 {
            let reader = Connection::open(p)?;
            reader.execute_batch(
                "PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON; PRAGMA query_only = ON; PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY; PRAGMA mmap_size = 134217728;",
            )?;
            readers.push(Mutex::new(reader));
        }
        db.readers = Arc::new(readers);
        Ok(db)
    }

    pub fn new_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON; PRAGMA cache_size = -16000; PRAGMA temp_store = MEMORY;",
        )?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: Arc::new(Vec::new()),
            next_reader: Arc::new(AtomicUsize::new(0)),
            db_path: None,
        };
        db.init_tables()?;
        Ok(db)
    }

    fn init_tables(&self) -> anyhow::Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::run_migrations(&mut conn)
    }

    fn write_conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn read_conn(&self) -> MutexGuard<'_, Connection> {
        if self.readers.is_empty() {
            self.conn.lock().unwrap_or_else(|e| e.into_inner())
        } else {
            let index = self.next_reader.fetch_add(1, Ordering::Relaxed) % self.readers.len();
            self.readers[index]
                .lock()
                .unwrap_or_else(|e| e.into_inner())
        }
    }

    fn get_column_names(conn: &Connection, table: &str) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(
            matches!(table, "movies" | "episodes"),
            "invalid table identifier"
        );
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", table))?;
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(Result::ok)
            .collect();
        Ok(cols)
    }

    fn run_migrations(conn: &mut Connection) -> anyhow::Result<()> {
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000; PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;",
        )?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );
            "#,
        )?;

        let applied_versions: std::collections::HashSet<i64> = {
            let mut stmt = conn.prepare("SELECT version FROM schema_migrations")?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            rows.filter_map(Result::ok).collect()
        };

        if !applied_versions.contains(&1) {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS movies (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    slug TEXT UNIQUE NOT NULL,
                    movie_type TEXT NOT NULL DEFAULT 'movie',
                    title_vi TEXT,
                    title_en TEXT,
                    search_text TEXT NOT NULL DEFAULT '',
                    year INTEGER,
                    quality TEXT,
                    score REAL,
                    genres_json TEXT NOT NULL DEFAULT '[]',
                    country TEXT,
                    poster TEXT,
                    backdrop TEXT,
                    overview TEXT,
                    total_episodes INTEGER,
                    stream TEXT,
                    servers_json TEXT NOT NULL DEFAULT '[]',
                    subtitles_json TEXT NOT NULL DEFAULT '[]',
                    audio_tracks_json TEXT NOT NULL DEFAULT '[]',
                    views INTEGER NOT NULL DEFAULT 0,
                    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
                );

                CREATE TABLE IF NOT EXISTS episodes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    movie_slug TEXT NOT NULL,
                    season INTEGER NOT NULL DEFAULT 1,
                    episode INTEGER NOT NULL,
                    title TEXT,
                    runtime INTEGER,
                    still TEXT,
                    sources_json TEXT NOT NULL DEFAULT '[]',
                    servers_json TEXT NOT NULL DEFAULT '[]',
                    subtitles_json TEXT NOT NULL DEFAULT '[]',
                    audio_tracks_json TEXT NOT NULL DEFAULT '[]',
                    UNIQUE(movie_slug, season, episode),
                    FOREIGN KEY (movie_slug) REFERENCES movies(slug) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_movies_type ON movies(movie_type);
                CREATE INDEX IF NOT EXISTS idx_episodes_movie ON episodes(movie_slug);

                CREATE TABLE IF NOT EXISTS home_cache (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    data_json TEXT NOT NULL,
                    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
                );

                CREATE TABLE IF NOT EXISTS playlist_cache (
                    cache_key TEXT PRIMARY KEY,
                    playlist_content TEXT NOT NULL,
                    expires_at INTEGER NOT NULL,
                    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
                );

                CREATE INDEX IF NOT EXISTS idx_playlist_cache_expires ON playlist_cache(expires_at);
                "#,
            )?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name) VALUES (1, 'base_schema')",
                [],
            )?;
            tx.commit()?;
            info!("Applied schema migration 1: base_schema");
        }

        if !applied_versions.contains(&2) {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let movie_cols = Self::get_column_names(&tx, "movies")?;
            if !movie_cols.contains(&"servers_json".to_string()) {
                tx.execute(
                    "ALTER TABLE movies ADD COLUMN servers_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )?;
            }
            if !movie_cols.contains(&"subtitles_json".to_string()) {
                tx.execute(
                    "ALTER TABLE movies ADD COLUMN subtitles_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )?;
            }
            if !movie_cols.contains(&"audio_tracks_json".to_string()) {
                tx.execute(
                    "ALTER TABLE movies ADD COLUMN audio_tracks_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )?;
            }
            if !movie_cols.contains(&"views".to_string()) {
                tx.execute(
                    "ALTER TABLE movies ADD COLUMN views INTEGER NOT NULL DEFAULT 0",
                    [],
                )?;
            }

            let ep_cols = Self::get_column_names(&tx, "episodes")?;
            if !ep_cols.contains(&"servers_json".to_string()) {
                tx.execute(
                    "ALTER TABLE episodes ADD COLUMN servers_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )?;
            }
            if !ep_cols.contains(&"subtitles_json".to_string()) {
                tx.execute(
                    "ALTER TABLE episodes ADD COLUMN subtitles_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )?;
            }
            if !ep_cols.contains(&"audio_tracks_json".to_string()) {
                tx.execute(
                    "ALTER TABLE episodes ADD COLUMN audio_tracks_json TEXT NOT NULL DEFAULT '[]'",
                    [],
                )?;
            }

            tx.execute(
                "INSERT INTO schema_migrations (version, name) VALUES (2, 'extra_json_columns')",
                [],
            )?;
            tx.commit()?;
            info!("Applied schema migration 2: extra_json_columns");
        }

        if !applied_versions.contains(&3) {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch(
                r#"
                DROP INDEX IF EXISTS idx_movies_slug;

                CREATE TABLE IF NOT EXISTS playlist_cache (
                    cache_key TEXT PRIMARY KEY,
                    playlist_content TEXT NOT NULL,
                    expires_at INTEGER NOT NULL,
                    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
                );

                CREATE INDEX IF NOT EXISTS idx_playlist_cache_expires ON playlist_cache(expires_at);
                "#,
            )?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name) VALUES (3, 'playlist_cache_and_index_cleanup')",
                [],
            )?;
            tx.commit()?;
            info!("Applied schema migration 3: playlist_cache_and_index_cleanup");
        }

        if !applied_versions.contains(&4) {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS crawler_leases (
                    name TEXT PRIMARY KEY,
                    owner_id TEXT NOT NULL,
                    fence_token INTEGER NOT NULL DEFAULT 1,
                    expires_at INTEGER NOT NULL,
                    acquired_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                "#,
            )?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name) VALUES (4, 'crawler_leases')",
                [],
            )?;
            tx.commit()?;
            info!("Applied schema migration 4: crawler_leases atomically");
        }

        if !applied_versions.contains(&5) {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS admin_task_logs (id INTEGER PRIMARY KEY AUTOINCREMENT, timestamp TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, level TEXT NOT NULL CHECK(level IN ('info','warn','error','success')), message TEXT NOT NULL);",
            )?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name) VALUES (5, 'admin_task_logs')",
                [],
            )?;
            tx.commit()?;
            info!("Applied schema migration 5: admin_task_logs");
        }

        if !applied_versions.contains(&6) {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            tx.execute_batch(
                r#"
                CREATE INDEX IF NOT EXISTS idx_movies_type_year_score ON movies(movie_type, year DESC, score DESC, id DESC);
                CREATE INDEX IF NOT EXISTS idx_movies_year_score ON movies(year DESC, score DESC, id DESC);
                CREATE INDEX IF NOT EXISTS idx_movies_updated_at ON movies(updated_at DESC, id DESC);
                CREATE INDEX IF NOT EXISTS idx_episodes_movie_season_ep ON episodes(movie_slug, season ASC, episode ASC);
                "#,
            )?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name) VALUES (6, 'perf_composite_indexes')",
                [],
            )?;
            tx.commit()?;
            info!("Applied schema migration 6: perf_composite_indexes");
        }

        Ok(())
    }

    pub fn get_playlist_cache(&self, cache_key: &str) -> anyhow::Result<Option<String>> {
        let conn = self.read_conn();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let mut stmt = conn.prepare(
            "SELECT playlist_content FROM playlist_cache WHERE cache_key = ?1 AND expires_at > ?2",
        )?;
        let mut rows = stmt.query(params![cache_key, now])?;
        if let Some(row) = rows.next()? {
            let content: String = row.get(0)?;
            return Ok(Some(content));
        }
        Ok(None)
    }

    pub fn save_playlist_cache(
        &self,
        cache_key: &str,
        content: &str,
        ttl_secs: u64,
    ) -> anyhow::Result<()> {
        let ttl = if ttl_secs == 0 { 24 * 3600 } else { ttl_secs };
        let conn = self.write_conn();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let expires_at = (now + ttl) as i64;

        conn.execute(
            r#"
            INSERT INTO playlist_cache (cache_key, playlist_content, expires_at, updated_at)
            VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
            ON CONFLICT(cache_key) DO UPDATE SET
                playlist_content = excluded.playlist_content,
                expires_at = excluded.expires_at,
                updated_at = CURRENT_TIMESTAMP
            "#,
            params![cache_key, content, expires_at],
        )?;
        Ok(())
    }

    pub fn cleanup_expired_playlist_cache(&self) -> anyhow::Result<usize> {
        let conn = self.write_conn();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let count = conn.execute(
            "DELETE FROM playlist_cache WHERE expires_at < ?1",
            params![now],
        )?;
        Ok(count)
    }

    pub fn check_health(&self) -> anyhow::Result<(i64, bool)> {
        let conn = self.read_conn();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version IN (1, 2, 3, 4, 5, 6)",
            [],
            |r| r.get(0),
        )?;
        let ping: i32 = conn.query_row("SELECT 1", [], |r| r.get(0))?;
        for table in [
            "movies",
            "episodes",
            "home_cache",
            "playlist_cache",
            "crawler_leases",
            "admin_task_logs",
        ] {
            conn.prepare(&format!("SELECT 1 FROM {table} LIMIT 0"))?;
        }
        Ok((count, ping == 1 && count == 6))
    }

    pub fn insert_admin_log(&self, level: &str, message: &str) -> anyhow::Result<()> {
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO admin_task_logs(level, message) VALUES (?1, ?2)",
            params![level, message],
        )?;
        conn.execute(
            "DELETE FROM admin_task_logs WHERE id <= COALESCE((SELECT MAX(id) FROM admin_task_logs) - 10000, 0)",
            [],
        )?;
        Ok(())
    }

    pub fn get_admin_logs(
        &self,
        after_id: Option<i64>,
        before_id: Option<i64>,
        limit: i64,
    ) -> anyhow::Result<(Vec<AdminLogRow>, bool)> {
        let conn = self.read_conn();
        let limit = limit.clamp(1, 500);
        let (sql, args): (&str, Vec<Box<dyn rusqlite::ToSql>>) = if let Some(id) = after_id {
            (
                "SELECT id,timestamp,level,message FROM admin_task_logs WHERE id > ? ORDER BY id ASC LIMIT ?",
                vec![Box::new(id), Box::new(limit + 1)],
            )
        } else if let Some(id) = before_id {
            (
                "SELECT id,timestamp,level,message FROM admin_task_logs WHERE id < ? ORDER BY id DESC LIMIT ?",
                vec![Box::new(id), Box::new(limit + 1)],
            )
        } else {
            (
                "SELECT id,timestamp,level,message FROM admin_task_logs ORDER BY id DESC LIMIT ?",
                vec![Box::new(limit + 1)],
            )
        };
        let mut stmt = conn.prepare(sql)?;
        let mut rows: Vec<AdminLogRow> = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        let has_more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        rows.reverse();
        Ok((rows, has_more))
    }

    pub fn get_all_admin_logs(&self) -> anyhow::Result<Vec<AdminLogRow>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT id,timestamp,level,message FROM admin_task_logs ORDER BY id ASC LIMIT 10001",
        )?;
        let rows: Vec<AdminLogRow> = stmt
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        anyhow::ensure!(rows.len() <= 10000, "admin log retention bound exceeded");
        Ok(rows)
    }

    pub fn acquire_crawler_lease(
        &self,
        name: &str,
        owner_id: &str,
        ttl_secs: u64,
    ) -> anyhow::Result<Option<i64>> {
        let mut conn = self.write_conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let expires_at = now + (ttl_secs as i64).max(5);

        let existing: Option<(String, i64, i64)> = match tx.query_row(
            "SELECT owner_id, fence_token, expires_at FROM crawler_leases WHERE name = ?1",
            params![name],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ) {
            Ok(row) => Some(row),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };

        match existing {
            None => {
                tx.execute(
                    r#"
                    INSERT INTO crawler_leases (name, owner_id, fence_token, expires_at, acquired_at, updated_at)
                    VALUES (?1, ?2, 1, ?3, ?4, ?4)
                    "#,
                    params![name, owner_id, expires_at, now],
                )?;
                tx.commit()?;
                Ok(Some(1))
            }
            Some((_cur_owner, cur_fence, cur_expires)) => {
                if cur_expires < now {
                    let new_fence = cur_fence + 1;
                    tx.execute(
                        r#"
                        UPDATE crawler_leases
                        SET owner_id = ?1, fence_token = ?2, expires_at = ?3, acquired_at = ?4, updated_at = ?4
                        WHERE name = ?5
                        "#,
                        params![owner_id, new_fence, expires_at, now, name],
                    )?;
                    tx.commit()?;
                    Ok(Some(new_fence))
                } else {
                    Ok(None)
                }
            }
        }
    }

    pub fn renew_crawler_lease(
        &self,
        name: &str,
        owner_id: &str,
        fence_token: i64,
        ttl_secs: u64,
    ) -> anyhow::Result<bool> {
        let conn = self.write_conn();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let new_expires_at = now + (ttl_secs as i64).max(5);

        let rows = conn.execute(
            r#"
            UPDATE crawler_leases
            SET expires_at = ?1, updated_at = ?2
            WHERE name = ?3 AND owner_id = ?4 AND fence_token = ?5 AND expires_at >= ?2
            "#,
            params![new_expires_at, now, name, owner_id, fence_token],
        )?;
        Ok(rows > 0)
    }

    pub fn release_crawler_lease(
        &self,
        name: &str,
        owner_id: &str,
        fence_token: i64,
    ) -> anyhow::Result<()> {
        let conn = self.write_conn();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        conn.execute(
            "UPDATE crawler_leases SET expires_at = ?1, updated_at = ?2 WHERE name = ?3 AND owner_id = ?4 AND fence_token = ?5",
            params![now - 1, now, name, owner_id, fence_token],
        )?;
        Ok(())
    }

    pub fn verify_crawler_fence(
        &self,
        name: &str,
        owner_id: &str,
        fence_token: i64,
    ) -> anyhow::Result<bool> {
        let conn = self.read_conn();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let valid: bool = match conn.query_row(
            "SELECT 1 FROM crawler_leases WHERE name = ?1 AND owner_id = ?2 AND fence_token = ?3 AND expires_at >= ?4",
            params![name, owner_id, fence_token, now],
            |_| Ok(true),
        ) {
            Ok(v) => v,
            Err(rusqlite::Error::QueryReturnedNoRows) => false,
            Err(e) => return Err(e.into()),
        };
        Ok(valid)
    }

    pub fn upsert_movie_with_fence(
        &self,
        movie: &Movie,
        owner_id: &str,
        fence_token: i64,
    ) -> anyhow::Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let valid: bool = match tx.query_row(
            "SELECT 1 FROM crawler_leases WHERE name = 'crawler_main' AND owner_id = ?1 AND fence_token = ?2 AND expires_at >= ?3",
            params![owner_id, fence_token, now],
            |_| Ok(true),
        ) {
            Ok(v) => v,
            Err(rusqlite::Error::QueryReturnedNoRows) => false,
            Err(e) => return Err(e.into()),
        };

        if !valid {
            anyhow::bail!("Crawler lease fence token expired or superseded during transaction");
        }

        Self::upsert_movie_conn(&tx, movie)?;
        tx.commit()?;
        Ok(())
    }

    /// Upsert a batch of movies inside a single atomic IMMEDIATE transaction under the active crawler fence.
    pub fn upsert_movies_batch_with_fence(
        &self,
        movies: &[Movie],
        owner_id: &str,
        fence_token: i64,
    ) -> anyhow::Result<()> {
        if movies.is_empty() {
            return Ok(());
        }
        let mut conn = self.write_conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let valid: bool = match tx.query_row(
            "SELECT 1 FROM crawler_leases WHERE name = 'crawler_main' AND owner_id = ?1 AND fence_token = ?2 AND expires_at >= ?3",
            params![owner_id, fence_token, now],
            |_| Ok(true),
        ) {
            Ok(v) => v,
            Err(rusqlite::Error::QueryReturnedNoRows) => false,
            Err(e) => return Err(e.into()),
        };

        if !valid {
            anyhow::bail!("Crawler lease fence token expired or superseded during batch transaction");
        }

        for movie in movies {
            Self::upsert_movie_conn(&tx, movie)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_crawler_lease(&self, name: &str) -> anyhow::Result<Option<(String, i64, i64)>> {
        let conn = self.read_conn();
        match conn.query_row(
            "SELECT owner_id, fence_token, expires_at FROM crawler_leases WHERE name = ?1",
            params![name],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ) {
            Ok(tuple) => Ok(Some(tuple)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn start_cleanup_task(
        &self,
        playlist_cache: Option<crate::playlist_cache::PlaylistCacheService>,
    ) {
        let db = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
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
                if let Some(ref cache) = playlist_cache {
                    let _ = cache.cleanup_expired_disk_cache().await;
                    cache.prune_memory_cache(std::time::Duration::from_secs(24 * 3600));
                }
            }
        });
    }

    pub fn seed_from_file<P: AsRef<Path>>(&self, path: P) -> anyhow::Result<usize> {
        let count: i64 = {
            let conn = self.write_conn();
            conn.query_row("SELECT COUNT(*) FROM movies", [], |r| r.get(0))?
        };

        if count > 0 {
            info!(
                "Database already has {} movies, skipping initial seed",
                count
            );
            return Ok(count as usize);
        }

        let file_path = path.as_ref();
        if !file_path.exists() {
            warn!("Seed file {:?} does not exist", file_path);
            return Ok(0);
        }

        let content = std::fs::read_to_string(file_path)
            .with_context(|| format!("Reading seed file {:?}", file_path))?;
        let movies: Vec<Movie> =
            serde_json::from_str(&content).with_context(|| "Parsing seed JSON")?;

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;

        let mut inserted = 0;
        for movie in &movies {
            Self::upsert_movie_conn(&tx, movie)?;
            inserted += 1;
        }

        tx.commit()?;
        info!(
            "Successfully seeded {} movies into database atomically",
            inserted
        );
        Ok(inserted)
    }

    pub fn upsert_movie(&self, movie: &Movie) -> anyhow::Result<()> {
        let conn = self.write_conn();
        Self::upsert_movie_conn(&conn, movie)
    }

    pub fn upsert_movie_conn(conn: &Connection, movie: &Movie) -> anyhow::Result<()> {
        let genres_json = serde_json::to_string(&movie.genres).unwrap_or_else(|_| "[]".to_string());
        let search_text = format!(
            "{} {} {}",
            movie.title_vi.as_deref().unwrap_or(""),
            movie.title_en.as_deref().unwrap_or(""),
            movie.slug
        )
        .to_lowercase();

        let stream_str = match &movie.stream {
            Some(serde_json::Value::String(s)) => {
                let unwrapped = crate::proxy::extract_raw_url_from_proxy(s);
                if unwrapped.trim().is_empty() {
                    None
                } else {
                    Some(unwrapped)
                }
            }
            Some(serde_json::Value::Object(obj)) => obj
                .get("hlsUrl")
                .or_else(|| obj.get("proxyStreamUrl"))
                .and_then(|v| v.as_str())
                .map(crate::proxy::extract_raw_url_from_proxy)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| Some(serde_json::to_string(obj).unwrap_or_default())),
            _ => None,
        };

        let normalized_servers: Vec<ServerSource> = movie
            .servers
            .iter()
            .cloned()
            .map(|mut srv| {
                srv.hls_url = crate::proxy::extract_raw_url_from_proxy(&srv.hls_url);
                srv.proxy_stream_url = sanitize_proxy_field(srv.proxy_stream_url, &srv.hls_url);
                srv
            })
            .collect();

        let servers_json =
            serde_json::to_string(&normalized_servers).unwrap_or_else(|_| "[]".to_string());
        let subtitles_json =
            serde_json::to_string(&movie.subtitles).unwrap_or_else(|_| "[]".to_string());
        let audio_tracks_json =
            serde_json::to_string(&movie.audio_tracks).unwrap_or_else(|_| "[]".to_string());

        conn.execute(
            r#"
            INSERT INTO movies (slug, movie_type, title_vi, title_en, search_text, year, quality, score, genres_json, country, poster, backdrop, overview, total_episodes, stream, servers_json, subtitles_json, audio_tracks_json, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, CURRENT_TIMESTAMP)
            ON CONFLICT(slug) DO UPDATE SET
                movie_type = excluded.movie_type,
                title_vi = COALESCE(excluded.title_vi, movies.title_vi),
                title_en = COALESCE(excluded.title_en, movies.title_en),
                search_text = excluded.search_text,
                year = COALESCE(excluded.year, movies.year),
                quality = COALESCE(excluded.quality, movies.quality),
                score = COALESCE(excluded.score, movies.score),
                genres_json = excluded.genres_json,
                country = COALESCE(excluded.country, movies.country),
                poster = COALESCE(excluded.poster, movies.poster),
                backdrop = COALESCE(excluded.backdrop, movies.backdrop),
                overview = COALESCE(excluded.overview, movies.overview),
                total_episodes = COALESCE(excluded.total_episodes, movies.total_episodes),
                stream = COALESCE(excluded.stream, movies.stream),
                servers_json = CASE WHEN excluded.servers_json != '[]' THEN excluded.servers_json ELSE movies.servers_json END,
                subtitles_json = CASE WHEN excluded.subtitles_json != '[]' THEN excluded.subtitles_json ELSE movies.subtitles_json END,
                audio_tracks_json = CASE WHEN excluded.audio_tracks_json != '[]' THEN excluded.audio_tracks_json ELSE movies.audio_tracks_json END,
                updated_at = CURRENT_TIMESTAMP
            "#,
            params![
                movie.slug,
                movie.movie_type,
                movie.title_vi,
                movie.title_en,
                search_text,
                movie.year,
                movie.quality,
                movie.score,
                genres_json,
                movie.country,
                movie.poster,
                movie.backdrop,
                movie.overview,
                movie.total_episodes,
                stream_str,
                servers_json,
                subtitles_json,
                audio_tracks_json,
            ],
        )?;

        for ep in &movie.episodes {
            let normalized_sources: Vec<Source> = ep
                .sources
                .iter()
                .cloned()
                .map(|mut src| {
                    src.hls_url = crate::proxy::extract_raw_url_from_proxy(&src.hls_url);
                    src.proxy_stream_url = sanitize_proxy_field(src.proxy_stream_url, &src.hls_url);
                    src
                })
                .collect();
            let normalized_ep_servers: Vec<ServerSource> = ep
                .servers
                .iter()
                .cloned()
                .map(|mut srv| {
                    srv.hls_url = crate::proxy::extract_raw_url_from_proxy(&srv.hls_url);
                    srv.proxy_stream_url = sanitize_proxy_field(srv.proxy_stream_url, &srv.hls_url);
                    srv
                })
                .collect();
            let sources_json =
                serde_json::to_string(&normalized_sources).unwrap_or_else(|_| "[]".to_string());
            let ep_servers_json =
                serde_json::to_string(&normalized_ep_servers).unwrap_or_else(|_| "[]".to_string());
            let ep_subtitles_json =
                serde_json::to_string(&ep.subtitles).unwrap_or_else(|_| "[]".to_string());
            let ep_audio_tracks_json =
                serde_json::to_string(&ep.audio_tracks).unwrap_or_else(|_| "[]".to_string());
            conn.execute(
                r#"
                INSERT INTO episodes (movie_slug, season, episode, title, runtime, still, sources_json, servers_json, subtitles_json, audio_tracks_json)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT(movie_slug, season, episode) DO UPDATE SET
                    title = excluded.title,
                    runtime = excluded.runtime,
                    still = excluded.still,
                    sources_json = excluded.sources_json,
                    servers_json = CASE WHEN excluded.servers_json != '[]' THEN excluded.servers_json ELSE episodes.servers_json END,
                    subtitles_json = CASE WHEN excluded.subtitles_json != '[]' THEN excluded.subtitles_json ELSE episodes.subtitles_json END,
                    audio_tracks_json = CASE WHEN excluded.audio_tracks_json != '[]' THEN excluded.audio_tracks_json ELSE episodes.audio_tracks_json END
                "#,
                params![
                    movie.slug,
                    ep.season,
                    ep.episode,
                    ep.title,
                    ep.runtime,
                    ep.still,
                    sources_json,
                    ep_servers_json,
                    ep_subtitles_json,
                    ep_audio_tracks_json,
                ],
            )?;
        }

        Ok(())
    }

    /// Create or update a movie from Admin CRUD endpoints while preserving existing episodes/servers
    /// when `stream` is left empty during metadata-only edits.
    pub fn admin_save_movie(
        &self,
        existing_slug: Option<&str>,
        movie: &Movie,
    ) -> anyhow::Result<String> {
        let mut conn = self.write_conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

        let genres_json = serde_json::to_string(&movie.genres).unwrap_or_else(|_| "[]".to_string());
        let search_text = format!(
            "{} {} {}",
            movie.title_vi.as_deref().unwrap_or(""),
            movie.title_en.as_deref().unwrap_or(""),
            movie.slug
        )
        .to_lowercase();

        let incoming_stream = movie
            .stream
            .as_ref()
            .and_then(|v| v.as_str())
            .map(crate::proxy::extract_raw_url_from_proxy)
            .filter(|s| !s.trim().is_empty());

        let lookup_slug = existing_slug.unwrap_or(&movie.slug);
        let current_row: Option<(Option<String>, String)> = tx
            .query_row(
                "SELECT stream, servers_json FROM movies WHERE slug = ?1",
                params![lookup_slug],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();

        if let Some(old_slug) = existing_slug {
            if old_slug != movie.slug {
                let target_taken: bool = tx
                    .query_row(
                        "SELECT 1 FROM movies WHERE slug = ?1",
                        params![movie.slug],
                        |_| Ok(true),
                    )
                    .unwrap_or(false);
                if target_taken {
                    anyhow::bail!("Slug '{}' already exists", movie.slug);
                }
            }
        }

        let (final_stream, final_servers_json) = if let Some((cur_stream, cur_servers_raw)) =
            current_row.clone()
        {
            let mut servers: Vec<ServerSource> =
                serde_json::from_str(&cur_servers_raw).unwrap_or_default();
            if let Some(ref new_hls) = incoming_stream {
                let proxy_url = crate::proxy::build_proxy_stream_url(new_hls);
                if let Some(first) = servers.first_mut() {
                    first.hls_url = new_hls.clone();
                    first.proxy_stream_url = Some(proxy_url);
                } else {
                    servers.push(ServerSource {
                        id: Some(serde_json::json!("server-vip-4k")),
                        label: "Server VIP (4K CDN)".to_string(),
                        hls_url: new_hls.clone(),
                        proxy_stream_url: Some(proxy_url),
                        quality: movie.quality.clone(),
                    });
                }
                let s_json = serde_json::to_string(&servers).unwrap_or_else(|_| "[]".to_string());
                (Some(new_hls.clone()), s_json)
            } else {
                (cur_stream, cur_servers_raw)
            }
        } else {
            let mut servers = Vec::new();
            if let Some(ref new_hls) = incoming_stream {
                servers.push(ServerSource {
                    id: Some(serde_json::json!("server-vip-4k")),
                    label: "Server VIP (4K CDN)".to_string(),
                    hls_url: new_hls.clone(),
                    proxy_stream_url: Some(crate::proxy::build_proxy_stream_url(new_hls)),
                    quality: movie.quality.clone(),
                });
            }
            let s_json = serde_json::to_string(&servers).unwrap_or_else(|_| "[]".to_string());
            (incoming_stream, s_json)
        };

        if current_row.is_some() {
            if let Some(old_slug) = existing_slug.filter(|&s| s != movie.slug) {
                tx.execute_batch("PRAGMA defer_foreign_keys = ON;")?;
                tx.execute(
                    "UPDATE movies SET slug = ?1, movie_type = ?2, title_vi = ?3, title_en = ?4, search_text = ?5, year = ?6, quality = ?7, score = ?8, genres_json = ?9, country = ?10, poster = ?11, backdrop = ?12, overview = ?13, total_episodes = ?14, stream = ?15, servers_json = ?16, updated_at = CURRENT_TIMESTAMP WHERE slug = ?17",
                    params![
                        movie.slug,
                        movie.movie_type,
                        movie.title_vi,
                        movie.title_en,
                        search_text,
                        movie.year,
                        movie.quality,
                        movie.score,
                        genres_json,
                        movie.country,
                        movie.poster,
                        movie.backdrop,
                        movie.overview,
                        movie.total_episodes,
                        final_stream,
                        final_servers_json,
                        old_slug,
                    ],
                )?;
                tx.execute(
                    "UPDATE episodes SET movie_slug = ?1 WHERE movie_slug = ?2",
                    params![movie.slug, old_slug],
                )?;
            } else {
                tx.execute(
                    "UPDATE movies SET movie_type = ?1, title_vi = ?2, title_en = ?3, search_text = ?4, year = ?5, quality = ?6, score = ?7, genres_json = ?8, country = ?9, poster = ?10, backdrop = ?11, overview = ?12, total_episodes = ?13, stream = ?14, servers_json = ?15, updated_at = CURRENT_TIMESTAMP WHERE slug = ?16",
                    params![
                        movie.movie_type,
                        movie.title_vi,
                        movie.title_en,
                        search_text,
                        movie.year,
                        movie.quality,
                        movie.score,
                        genres_json,
                        movie.country,
                        movie.poster,
                        movie.backdrop,
                        movie.overview,
                        movie.total_episodes,
                        final_stream,
                        final_servers_json,
                        lookup_slug,
                    ],
                )?;
            }
        } else {
            tx.execute(
                r#"
                INSERT INTO movies (slug, movie_type, title_vi, title_en, search_text, year, quality, score, genres_json, country, poster, backdrop, overview, total_episodes, stream, servers_json, subtitles_json, audio_tracks_json, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, '[]', '[]', CURRENT_TIMESTAMP)
                "#,
                params![
                    movie.slug,
                    movie.movie_type,
                    movie.title_vi,
                    movie.title_en,
                    search_text,
                    movie.year,
                    movie.quality,
                    movie.score,
                    genres_json,
                    movie.country,
                    movie.poster,
                    movie.backdrop,
                    movie.overview,
                    movie.total_episodes,
                    final_stream,
                    final_servers_json,
                ],
            )?;
        }

        let _ = tx.execute("DELETE FROM home_cache WHERE id = 1", []);
        tx.commit()?;
        Ok(movie.slug.clone())
    }

    /// Delete movie and all associated episodes atomically, returning `true` if a row was removed.
    pub fn delete_movie_by_slug(&self, slug: &str) -> anyhow::Result<bool> {
        let mut conn = self.write_conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM episodes WHERE movie_slug = ?1", params![slug])?;
        let deleted = tx.execute("DELETE FROM movies WHERE slug = ?1", params![slug])?;
        if deleted > 0 {
            let _ = tx.execute("DELETE FROM home_cache WHERE id = 1", []);
        }
        tx.commit()?;
        Ok(deleted > 0)
    }

    pub fn get_movies_filtered(
        &self,
        query: &MoviesQuery,
    ) -> anyhow::Result<(Vec<MovieSummary>, i64)> {
        self.get_movies_filtered_inner(query, true)
    }

    pub fn get_movies_list_only(
        &self,
        genre: Option<&str>,
        movie_type: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> anyhow::Result<(Vec<MovieSummary>, i64)> {
        let q = MoviesQuery {
            genre: genre.map(ToString::to_string),
            movie_type: movie_type.map(ToString::to_string),
            limit: Some(limit as usize),
            offset: Some(offset as usize),
            ..Default::default()
        };
        self.get_movies_filtered_inner(&q, false)
    }

    fn get_movies_filtered_inner(
        &self,
        query: &MoviesQuery,
        include_total: bool,
    ) -> anyhow::Result<(Vec<MovieSummary>, i64)> {
        let conn = self.read_conn();

        let mut where_clauses = Vec::new();
        let mut query_params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        let effective_search = query
            .search
            .as_ref()
            .or(query.q.as_ref())
            .or(query.keyword.as_ref());
        if let Some(s) = effective_search {
            if !s.trim().is_empty() {
                let escaped = escape_like(&s.trim().to_lowercase());
                let pattern = format!("%{}%", escaped);
                where_clauses.push(
                    "(search_text LIKE ? ESCAPE '\\' OR title_vi LIKE ? ESCAPE '\\' OR title_en LIKE ? ESCAPE '\\' OR slug LIKE ? ESCAPE '\\')",
                );
                query_params.push(Box::new(pattern.clone()));
                query_params.push(Box::new(pattern.clone()));
                query_params.push(Box::new(pattern.clone()));
                query_params.push(Box::new(pattern));
            }
        }

        if let Some(ref g) = query.genre {
            if !g.trim().is_empty() && g != "all" {
                let genre_name = genre_name_for_slug(g.trim()).unwrap_or(g.trim());
                if genre_name == "Gay Cấn" || genre_name == "Gây Cấn" {
                    where_clauses.push(
                        "(genres_json LIKE ? ESCAPE '\\' OR genres_json LIKE ? ESCAPE '\\')",
                    );
                    query_params.push(Box::new("%Gay Cấn%".to_string()));
                    query_params.push(Box::new("%Gây Cấn%".to_string()));
                } else {
                    let pattern = format!("%{}%", escape_like(genre_name));
                    where_clauses.push("genres_json LIKE ? ESCAPE '\\'");
                    query_params.push(Box::new(pattern));
                }
            }
        }

        let effective_type = query.movie_type.as_ref().or(query.category.as_ref());
        if let Some(mt) = effective_type {
            let mt_trimmed = mt.trim();
            if !mt_trimmed.is_empty() && mt_trimmed != "all" {
                let mapped = match mt_trimmed {
                    "phim-bo" | "tv-shows" | "series" | "tv" => "tv",
                    "phim-le" | "single" | "movie" => "movie",
                    other => other,
                };
                if mapped == "tv" || mapped == "movie" {
                    where_clauses.push("movie_type = ?");
                    query_params.push(Box::new(mapped.to_string()));
                } else if let Some(genre_name) = genre_name_for_slug(mapped) {
                    where_clauses.push("genres_json LIKE ? ESCAPE '\\'");
                    query_params.push(Box::new(format!("%{}%", escape_like(genre_name))));
                }
            }
        }

        if let Some(ref c) = query.country {
            if !c.trim().is_empty() && c != "all" {
                let aliases = country_names_for_slug(c.trim());
                if aliases.is_empty() {
                    where_clauses.push("country LIKE ? ESCAPE '\\'");
                    query_params.push(Box::new(format!("%{}%", escape_like(c.trim()))));
                } else {
                    where_clauses.push(
                        "(country LIKE ? ESCAPE '\\' OR country LIKE ? ESCAPE '\\' OR country LIKE ? ESCAPE '\\' OR country LIKE ? ESCAPE '\\' OR country LIKE ? ESCAPE '\\')",
                    );
                    for index in 0..5 {
                        let alias = aliases.get(index).copied().unwrap_or(aliases[0]);
                        query_params.push(Box::new(format!("%{}%", escape_like(alias))));
                    }
                }
            }
        }

        if let Some(ref y) = query.year {
            let y_trimmed = y.trim();
            if !y_trimmed.is_empty() && y_trimmed != "all" {
                if let Some(rest) = y_trimmed.strip_prefix("<=") {
                    if let Ok(val) = rest.trim().parse::<i32>() {
                        where_clauses.push("year <= ?");
                        query_params.push(Box::new(val));
                    }
                } else if let Some(rest) = y_trimmed.strip_prefix('<') {
                    if let Ok(val) = rest.trim().parse::<i32>() {
                        where_clauses.push("year < ?");
                        query_params.push(Box::new(val));
                    }
                } else if let Some(rest) = y_trimmed.strip_prefix(">=") {
                    if let Ok(val) = rest.trim().parse::<i32>() {
                        where_clauses.push("year >= ?");
                        query_params.push(Box::new(val));
                    }
                } else if let Some(rest) = y_trimmed.strip_prefix('>') {
                    if let Ok(val) = rest.trim().parse::<i32>() {
                        where_clauses.push("year > ?");
                        query_params.push(Box::new(val));
                    }
                } else if y_trimmed.contains('-') {
                    let parts: Vec<&str> = y_trimmed.split('-').collect();
                    if parts.len() == 2 {
                        if let (Ok(y1), Ok(y2)) =
                            (parts[0].trim().parse::<i32>(), parts[1].trim().parse::<i32>())
                        {
                            where_clauses.push("year BETWEEN ? AND ?");
                            query_params.push(Box::new(y1));
                            query_params.push(Box::new(y2));
                        }
                    }
                } else if let Ok(val) = y_trimmed.parse::<i32>() {
                    where_clauses.push("year = ?");
                    query_params.push(Box::new(val));
                }
            }
        }

        if let Some(ref q) = query.quality {
            if !q.trim().is_empty() && q != "all" {
                let pattern = format!("%{}%", escape_like(q.trim()));
                where_clauses.push("quality LIKE ? ESCAPE '\\'");
                query_params.push(Box::new(pattern));
            }
        }

        if let Some(ref t) = query.track {
            match t.to_lowercase().as_str() {
                "tm" => {
                    where_clauses.push("(audio_tracks_json LIKE '%Thuyết minh%' OR audio_tracks_json LIKE '%thuyết minh%' OR audio_tracks_json LIKE '%Lồng tiếng%' OR audio_tracks_json LIKE '%lồng tiếng%')");
                }
                "pd" => {
                    where_clauses.push("(subtitles_json LIKE '%\"vi\"%' OR subtitles_json LIKE '%Tiếng Việt%' OR subtitles_json != '[]')");
                }
                "both" => {
                    where_clauses.push("((audio_tracks_json LIKE '%Thuyết minh%' OR audio_tracks_json LIKE '%thuyết minh%' OR audio_tracks_json LIKE '%Lồng tiếng%' OR audio_tracks_json LIKE '%lồng tiếng%') AND (subtitles_json LIKE '%\"vi\"%' OR subtitles_json LIKE '%Tiếng Việt%' OR subtitles_json != '[]'))");
                }
                _ => {}
            }
        }

        let order_clause = match query.sort.as_deref().unwrap_or("default") {
            "latest" => "ORDER BY updated_at DESC, id DESC",
            "score" => "ORDER BY score DESC, id DESC",
            "views" => "ORDER BY views DESC, score DESC, id DESC",
            "year" | "year_desc" => "ORDER BY year DESC, score DESC, id DESC",
            "name_asc" => {
                "ORDER BY COALESCE(NULLIF(title_vi,''), NULLIF(title_en,''), slug) COLLATE NOCASE ASC, id DESC"
            }
            _ => "ORDER BY year DESC, score DESC, id DESC",
        };

        let limit = query.limit.unwrap_or(24).clamp(1, 100) as i64;
        let offset = query.offset.unwrap_or_else(|| {
            if let Some(p) = query.page {
                (p.max(1) - 1) * (limit as usize)
            } else {
                0
            }
        }) as i64;

        let where_sql = if where_clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", where_clauses.join(" AND "))
        };

        let total: i64 = if include_total {
            let count_sql = format!("SELECT COUNT(*) FROM movies {}", where_sql);
            let mut count_stmt = conn.prepare_cached(&count_sql)?;
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                query_params.iter().map(|p| p.as_ref()).collect();
            count_stmt.query_row(param_refs.as_slice(), |r| r.get(0))?
        } else {
            0
        };

        let query_sql = format!(
            r#"
            SELECT id, slug, movie_type, title_vi, title_en, year, quality, score, genres_json, poster, backdrop, total_episodes
            FROM movies
            {}
            {}
            LIMIT ? OFFSET ?
            "#,
            where_sql, order_clause
        );

        let mut stmt = conn.prepare_cached(&query_sql)?;
        let mut full_params = query_params;
        full_params.push(Box::new(limit));
        full_params.push(Box::new(offset));
        let full_param_refs: Vec<&dyn rusqlite::ToSql> =
            full_params.iter().map(|p| p.as_ref()).collect();

        let rows = stmt.query_map(full_param_refs.as_slice(), |row| {
            let genres_raw: String = row.get(8)?;
            let genres: Vec<String> = serde_json::from_str(&genres_raw).unwrap_or_default();
            Ok(MovieSummary {
                id: row.get(0)?,
                slug: row.get(1)?,
                movie_type: row.get(2)?,
                title_vi: row.get(3)?,
                title_en: row.get(4)?,
                year: row.get(5)?,
                quality: row.get(6)?,
                score: row.get(7)?,
                genres,
                poster: row.get(9)?,
                backdrop: row.get(10)?,
                total_episodes: row.get(11)?,
            })
        })?;

        let mut summaries = Vec::new();
        for r in rows {
            summaries.push(r?);
        }

        Ok((summaries, total))
    }

    pub fn get_movies(
        &self,
        search: Option<&str>,
        genre: Option<&str>,
        movie_type: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> anyhow::Result<(Vec<MovieSummary>, i64)> {
        let q = MoviesQuery {
            search: search.map(ToString::to_string),
            genre: genre.map(ToString::to_string),
            movie_type: movie_type.map(ToString::to_string),
            limit: Some(limit as usize),
            offset: Some(offset as usize),
            ..Default::default()
        };
        self.get_movies_filtered(&q)
    }

    pub fn search_suggest(&self, query: &str, limit: usize) -> anyhow::Result<Vec<MovieSummary>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let conn = self.read_conn();
        let escaped = escape_like(&trimmed.to_lowercase());
        let pattern_full = format!("%{}%", escaped);
        let exact = trimmed.to_lowercase();
        let prefix = format!("{}%", escaped);
        let limit_val = limit.clamp(1, 20) as i64;

        let mut stmt = conn.prepare(
            r#"
            SELECT id, slug, movie_type, title_vi, title_en, year, quality, score, genres_json, poster, backdrop, total_episodes
            FROM movies
            WHERE search_text LIKE ?1 ESCAPE '\' OR title_vi LIKE ?1 ESCAPE '\' OR title_en LIKE ?1 ESCAPE '\' OR slug LIKE ?1 ESCAPE '\'
            ORDER BY
                CASE
                    WHEN lower(slug) = ?2 THEN 1
                    WHEN lower(title_vi) LIKE ?3 ESCAPE '\' THEN 2
                    WHEN lower(title_en) LIKE ?3 ESCAPE '\' THEN 3
                    ELSE 4
                END,
                score DESC NULLS LAST,
                year DESC NULLS LAST,
                id DESC
            LIMIT ?4
            "#,
        )?;

        let rows = stmt.query_map(params![pattern_full, exact, prefix, limit_val], |row| {
            let genres_raw: String = row.get(8)?;
            let genres: Vec<String> = serde_json::from_str(&genres_raw).unwrap_or_default();
            Ok(MovieSummary {
                id: row.get(0)?,
                slug: row.get(1)?,
                movie_type: row.get(2)?,
                title_vi: row.get(3)?,
                title_en: row.get(4)?,
                year: row.get(5)?,
                quality: row.get(6)?,
                score: row.get(7)?,
                genres,
                poster: row.get(9)?,
                backdrop: row.get(10)?,
                total_episodes: row.get(11)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn get_movies_by_slugs(&self, slugs: &[String]) -> anyhow::Result<Vec<MovieSummary>> {
        let mut clean_slugs = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for s in slugs {
            let trimmed = s.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                clean_slugs.push(trimmed.to_string());
                if clean_slugs.len() >= 50 {
                    break;
                }
            }
        }

        if clean_slugs.is_empty() {
            return Ok(Vec::new());
        }

        let placeholders: Vec<String> =
            (1..=clean_slugs.len()).map(|i| format!("?{}", i)).collect();
        let sql = format!(
            r#"
            SELECT id, slug, movie_type, title_vi, title_en, year, quality, score, genres_json, poster, backdrop, total_episodes
            FROM movies
            WHERE slug IN ({})
            "#,
            placeholders.join(", ")
        );

        let conn = self.read_conn();
        let mut stmt = conn.prepare(&sql)?;

        let param_refs: Vec<&dyn rusqlite::ToSql> =
            clean_slugs.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
        let rows = stmt.query_map(param_refs.as_slice(), |row| {
            let genres_raw: String = row.get(8)?;
            let genres: Vec<String> = serde_json::from_str(&genres_raw).unwrap_or_default();
            Ok(MovieSummary {
                id: row.get(0)?,
                slug: row.get(1)?,
                movie_type: row.get(2)?,
                title_vi: row.get(3)?,
                title_en: row.get(4)?,
                year: row.get(5)?,
                quality: row.get(6)?,
                score: row.get(7)?,
                genres,
                poster: row.get(9)?,
                backdrop: row.get(10)?,
                total_episodes: row.get(11)?,
            })
        })?;

        let mut map: std::collections::HashMap<String, MovieSummary> =
            std::collections::HashMap::new();
        for r in rows {
            let item = r?;
            map.insert(item.slug.clone(), item);
        }

        let mut ordered = Vec::new();
        for slug in &clean_slugs {
            if let Some(movie) = map.remove(slug) {
                ordered.push(movie);
            }
        }

        Ok(ordered)
    }

    pub fn get_recommendations(
        &self,
        slug: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<MovieSummary>> {
        let max_items = limit.clamp(1, 24);
        let movie_opt = self.get_movie_by_slug(slug)?;

        let conn = self.read_conn();
        let mut results = Vec::new();
        let mut seen_slugs = std::collections::HashSet::new();
        seen_slugs.insert(slug.to_string());

        if let Some(target) = movie_opt {
            let mut genre_clauses = Vec::new();
            let mut query_params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
            query_params.push(Box::new(slug.to_string()));

            for g in &target.genres {
                if !g.trim().is_empty() {
                    let pattern = format!("%\"{}\"%", escape_like(g.trim()));
                    genre_clauses.push("genres_json LIKE ? ESCAPE '\\'");
                    query_params.push(Box::new(pattern));
                }
            }

            let where_sql = if !genre_clauses.is_empty() {
                format!("WHERE slug != ?1 AND ({})", genre_clauses.join(" OR "))
            } else {
                query_params.push(Box::new(target.movie_type.clone()));
                "WHERE slug != ?1 AND movie_type = ?2".to_string()
            };

            let query_sql = format!(
                r#"
                SELECT id, slug, movie_type, title_vi, title_en, year, quality, score, genres_json, poster, backdrop, total_episodes
                FROM movies
                {}
                ORDER BY score DESC NULLS LAST, year DESC NULLS LAST, id DESC
                LIMIT ?
                "#,
                where_sql
            );

            let mut stmt = conn.prepare(&query_sql)?;
            let mut full_params = query_params;
            full_params.push(Box::new(max_items as i64));
            let param_refs: Vec<&dyn rusqlite::ToSql> =
                full_params.iter().map(|p| p.as_ref()).collect();

            let rows = stmt.query_map(param_refs.as_slice(), |row| {
                let genres_raw: String = row.get(8)?;
                let genres: Vec<String> = serde_json::from_str(&genres_raw).unwrap_or_default();
                Ok(MovieSummary {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    movie_type: row.get(2)?,
                    title_vi: row.get(3)?,
                    title_en: row.get(4)?,
                    year: row.get(5)?,
                    quality: row.get(6)?,
                    score: row.get(7)?,
                    genres,
                    poster: row.get(9)?,
                    backdrop: row.get(10)?,
                    total_episodes: row.get(11)?,
                })
            })?;

            for r in rows {
                let item = r?;
                if seen_slugs.insert(item.slug.clone()) {
                    results.push(item);
                }
            }
        }

        if results.len() < max_items {
            let needed = max_items - results.len();
            let mut stmt = conn.prepare(
                r#"
                SELECT id, slug, movie_type, title_vi, title_en, year, quality, score, genres_json, poster, backdrop, total_episodes
                FROM movies
                WHERE slug != ?1
                ORDER BY score DESC NULLS LAST, year DESC NULLS LAST, id DESC
                LIMIT ?2
                "#,
            )?;
            let rows = stmt.query_map(params![slug, (needed + 10) as i64], |row| {
                let genres_raw: String = row.get(8)?;
                let genres: Vec<String> = serde_json::from_str(&genres_raw).unwrap_or_default();
                Ok(MovieSummary {
                    id: row.get(0)?,
                    slug: row.get(1)?,
                    movie_type: row.get(2)?,
                    title_vi: row.get(3)?,
                    title_en: row.get(4)?,
                    year: row.get(5)?,
                    quality: row.get(6)?,
                    score: row.get(7)?,
                    genres,
                    poster: row.get(9)?,
                    backdrop: row.get(10)?,
                    total_episodes: row.get(11)?,
                })
            })?;

            for r in rows {
                let item = r?;
                if seen_slugs.insert(item.slug.clone()) {
                    results.push(item);
                    if results.len() >= max_items {
                        break;
                    }
                }
            }
        }

        Ok(results)
    }

    pub fn get_movie_by_slug(&self, slug: &str) -> anyhow::Result<Option<Movie>> {
        let conn = self.read_conn();

        let mut movie_opt: Option<Movie> = conn
            .query_row(
                r#"
                SELECT id, slug, movie_type, title_vi, title_en, year, quality, score, genres_json, country, poster, backdrop, overview, total_episodes, stream, servers_json, subtitles_json, audio_tracks_json
                FROM movies WHERE slug = ?1
                "#,
                params![slug],
                |row| {
                    let genres_raw: String = row.get(8)?;
                    let genres: Vec<String> =
                        serde_json::from_str(&genres_raw).unwrap_or_default();
                    let servers_raw: String = row.get(15).unwrap_or_else(|_| "[]".to_string());
                    let servers: Vec<ServerSource> = serde_json::from_str::<Vec<ServerSource>>(
                        &servers_raw,
                    )
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut srv| {
                        srv.hls_url = crate::proxy::extract_raw_url_from_proxy(&srv.hls_url);
                        srv.proxy_stream_url =
                            sanitize_proxy_field(srv.proxy_stream_url, &srv.hls_url);
                        srv
                    })
                    .collect();
                    let subtitles_raw: String = row.get(16).unwrap_or_else(|_| "[]".to_string());
                    let subtitles: Vec<SubtitleTrack> =
                        serde_json::from_str(&subtitles_raw).unwrap_or_default();
                    let audio_tracks_raw: String =
                        row.get(17).unwrap_or_else(|_| "[]".to_string());
                    let audio_tracks: Vec<AudioTrack> =
                        serde_json::from_str(&audio_tracks_raw).unwrap_or_default();
                    let raw_stream: Option<String> = row.get(14)?;
                    let clean_stream = raw_stream
                        .map(|s| crate::proxy::extract_raw_url_from_proxy(&s))
                        .map(serde_json::Value::String);

                    Ok(Movie {
                        id: Some(serde_json::json!(row.get::<_, i64>(0)?)),
                        slug: row.get(1)?,
                        movie_type: row.get(2)?,
                        title_vi: row.get(3)?,
                        title_en: row.get(4)?,
                        year: row.get(5)?,
                        quality: row.get(6)?,
                        score: row.get(7)?,
                        genres,
                        country: row.get(9)?,
                        poster: row.get(10)?,
                        backdrop: row.get(11)?,
                        overview: row.get(12)?,
                        total_episodes: row.get(13)?,
                        stream: clean_stream,
                        episodes: Vec::new(),
                        servers,
                        subtitles,
                        audio_tracks,
                    })
                },
            )
            .ok();

        if let Some(ref mut movie) = movie_opt {
            let mut ep_stmt = conn.prepare(
                r#"
                SELECT id, season, episode, title, runtime, still, sources_json, servers_json, subtitles_json, audio_tracks_json
                FROM episodes
                WHERE movie_slug = ?1
                ORDER BY season ASC, episode ASC
                "#,
            )?;

            let ep_rows = ep_stmt.query_map(params![slug], |row| {
                let sources_raw: String = row.get(6)?;
                let sources: Vec<Source> = serde_json::from_str::<Vec<Source>>(&sources_raw)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|mut src| {
                        src.hls_url = crate::proxy::extract_raw_url_from_proxy(&src.hls_url);
                        src.proxy_stream_url =
                            sanitize_proxy_field(src.proxy_stream_url, &src.hls_url);
                        src
                    })
                    .collect();
                let servers_raw: String = row.get(7).unwrap_or_else(|_| "[]".to_string());
                let servers: Vec<ServerSource> = serde_json::from_str::<Vec<ServerSource>>(
                    &servers_raw,
                )
                .unwrap_or_default()
                .into_iter()
                .map(|mut srv| {
                    srv.hls_url = crate::proxy::extract_raw_url_from_proxy(&srv.hls_url);
                    srv.proxy_stream_url =
                        sanitize_proxy_field(srv.proxy_stream_url, &srv.hls_url);
                    srv
                })
                .collect();
                let subtitles_raw: String = row.get(8).unwrap_or_else(|_| "[]".to_string());
                let subtitles: Vec<SubtitleTrack> =
                    serde_json::from_str(&subtitles_raw).unwrap_or_default();
                let audio_tracks_raw: String = row.get(9).unwrap_or_else(|_| "[]".to_string());
                let audio_tracks: Vec<AudioTrack> =
                    serde_json::from_str(&audio_tracks_raw).unwrap_or_default();

                Ok(Episode {
                    id: Some(row.get(0)?),
                    movie_slug: slug.to_string(),
                    season: row.get(1)?,
                    episode: row.get(2)?,
                    title: row.get(3)?,
                    runtime: row.get(4)?,
                    still: row.get(5)?,
                    sources,
                    servers,
                    subtitles,
                    audio_tracks,
                })
            })?;

            for ep in ep_rows {
                movie.episodes.push(ep?);
            }
        }

        Ok(movie_opt)
    }

    /// Resolve `(slug, season, episode)` from a stream URL or `/api/hls/<token>/` token across both `episodes` and `movies`.
    pub fn find_stream_context_by_url(
        &self,
        url: &str,
    ) -> Option<(String, Option<i32>, Option<i32>)> {
        let conn = self.read_conn();
        let clean_url = crate::proxy::extract_raw_url_from_proxy(url);

        if let Some(idx) = clean_url.find("/api/hls/") {
            let after = &clean_url[idx + 9..];
            let token_part = after.split('/').next().unwrap_or(after);
            let token = token_part.split('?').next().unwrap_or(token_part);
            if token.len() >= 4 {
                let pattern = format!("%{}%", escape_like(token));
                if let Ok((slug, season, ep)) = conn.query_row(
                    "SELECT movie_slug, season, episode FROM episodes WHERE sources_json LIKE ?1 ESCAPE '\\' OR servers_json LIKE ?1 ESCAPE '\\' LIMIT 1",
                    params![pattern],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?, row.get::<_, i32>(2)?)),
                ) {
                    return Some((slug, Some(season), Some(ep)));
                }
                if let Ok(slug) = conn.query_row(
                    "SELECT slug FROM movies WHERE stream LIKE ?1 ESCAPE '\\' OR servers_json LIKE ?1 ESCAPE '\\' LIMIT 1",
                    params![pattern],
                    |row| row.get::<_, String>(0),
                ) {
                    return Some((slug, None, None));
                }
            }
        }

        let pattern_full = format!("%{}%", escape_like(&clean_url));
        if let Ok((slug, season, ep)) = conn.query_row(
            "SELECT movie_slug, season, episode FROM episodes WHERE sources_json LIKE ?1 ESCAPE '\\' OR servers_json LIKE ?1 ESCAPE '\\' LIMIT 1",
            params![pattern_full],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?, row.get::<_, i32>(2)?)),
        ) {
            return Some((slug, Some(season), Some(ep)));
        }

        conn.query_row(
            "SELECT slug FROM movies WHERE stream LIKE ?1 ESCAPE '\\' OR servers_json LIKE ?1 ESCAPE '\\' LIMIT 1",
            params![pattern_full],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .map(|slug| (slug, None, None))
    }

    pub fn find_slug_by_stream_url(&self, url: &str) -> Option<String> {
        self.find_stream_context_by_url(url)
            .map(|(slug, _, _)| slug)
    }

    pub fn update_movie_stream(&self, slug: &str, new_hls_url: &str) -> anyhow::Result<bool> {
        let trimmed_url = crate::proxy::extract_raw_url_from_proxy(new_hls_url);
        let trimmed_url = trimmed_url.trim();
        if trimmed_url.is_empty() {
            return Ok(false);
        }

        let conn = self.write_conn();

        let current: Option<(Option<String>, String)> = conn
            .query_row(
                "SELECT stream, servers_json FROM movies WHERE slug = ?1",
                params![slug],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();

        if let Some((cur_stream, servers_json_str)) = current {
            if let Some(ref existing) = cur_stream {
                if existing == trimmed_url {
                    return Ok(false);
                }
            }

            let mut servers: Vec<ServerSource> =
                serde_json::from_str(&servers_json_str).unwrap_or_default();
            let proxy_url = crate::proxy::build_proxy_stream_url(trimmed_url);

            if let Some(first) = servers.first_mut() {
                first.hls_url = trimmed_url.to_string();
                first.proxy_stream_url = Some(proxy_url);
            } else {
                servers.push(ServerSource {
                    id: Some(serde_json::json!("server-vip-4k")),
                    label: "Server VIP (4K CDN)".to_string(),
                    hls_url: trimmed_url.to_string(),
                    proxy_stream_url: Some(proxy_url),
                    quality: Some("4K".to_string()),
                });
            }

            let new_servers_json =
                serde_json::to_string(&servers).unwrap_or_else(|_| "[]".to_string());
            let updated = conn.execute(
                r#"
                UPDATE movies
                SET stream = ?1, servers_json = ?2, updated_at = CURRENT_TIMESTAMP
                WHERE slug = ?3
                "#,
                params![trimmed_url, new_servers_json, slug],
            )?;

            info!("Updated stream & servers_json for movie {}", slug);
            Ok(updated > 0)
        } else {
            Ok(false)
        }
    }

    pub fn get_stats(&self) -> anyhow::Result<(i64, i64, i64)> {
        let conn = self.read_conn();
        let tuple = conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN movie_type = 'movie' THEN 1 ELSE 0 END), 0), COALESCE(SUM(CASE WHEN movie_type = 'tv' THEN 1 ELSE 0 END), 0) FROM movies",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
            )
            .unwrap_or((0, 0, 0));
        Ok(tuple)
    }

    pub fn get_detail_movie_count(&self) -> anyhow::Result<i64> {
        let conn = self.read_conn();
        Ok(conn.query_row(
            "SELECT COUNT(DISTINCT movie_slug) FROM episodes",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn save_home_cache(&self, home: &HomeResponse) -> anyhow::Result<()> {
        let conn = self.write_conn();
        let json_str = serde_json::to_string(home)?;
        conn.execute(
            r#"
            INSERT INTO home_cache (id, data_json, updated_at)
            VALUES (1, ?1, CURRENT_TIMESTAMP)
            ON CONFLICT(id) DO UPDATE SET
                data_json = excluded.data_json,
                updated_at = CURRENT_TIMESTAMP
            "#,
            params![json_str],
        )?;
        Ok(())
    }

    pub fn save_home_cache_with_fence(
        &self,
        home: &HomeResponse,
        owner_id: &str,
        fence_token: i64,
    ) -> anyhow::Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        let active = tx.query_row(
            "SELECT 1 FROM crawler_leases WHERE name = 'crawler_main' AND owner_id = ?1 AND fence_token = ?2 AND expires_at >= ?3",
            params![owner_id, fence_token, now],
            |_| Ok(()),
        );
        match active {
            Ok(()) => {}
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                anyhow::bail!("Crawler lease expired or superseded")
            }
            Err(error) => return Err(error.into()),
        }
        let json_str = serde_json::to_string(home)?;
        tx.execute(
            "INSERT INTO home_cache (id, data_json, updated_at) VALUES (1, ?1, CURRENT_TIMESTAMP) \
             ON CONFLICT(id) DO UPDATE SET data_json = excluded.data_json, updated_at = CURRENT_TIMESTAMP",
            params![json_str],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get_home_cache(&self) -> anyhow::Result<Option<HomeResponse>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare("SELECT data_json FROM home_cache WHERE id = 1")?;
        let res = stmt.query_row([], |row| {
            let json_str: String = row.get(0)?;
            Ok(json_str)
        });
        match res {
            Ok(json_str) => {
                let home: HomeResponse = serde_json::from_str(&json_str)?;
                Ok(Some(home))
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn get_home_cache_age_seconds(&self) -> anyhow::Result<Option<u64>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT CAST((strftime('%s', 'now') - strftime('%s', updated_at)) AS INTEGER) FROM home_cache WHERE id = 1",
        )?;
        let res = stmt.query_row([], |row| {
            let age: i64 = row.get(0)?;
            Ok(age)
        });
        match res {
            Ok(age) => Ok(Some(age.max(0) as u64)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn get_movie_summary_by_slug(&self, slug: &str) -> anyhow::Result<Option<MovieSummary>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, slug, movie_type, title_vi, title_en, year, quality, score, genres_json, poster, backdrop, total_episodes
            FROM movies WHERE slug = ?1
            "#,
        )?;
        let res = stmt.query_row(params![slug], |row| {
            let genres_raw: String = row.get(8)?;
            let genres: Vec<String> = serde_json::from_str(&genres_raw).unwrap_or_default();
            Ok(MovieSummary {
                id: row.get(0)?,
                slug: row.get(1)?,
                movie_type: row.get(2)?,
                title_vi: row.get(3)?,
                title_en: row.get(4)?,
                year: row.get(5)?,
                quality: row.get(6)?,
                score: row.get(7)?,
                genres,
                poster: row.get(9)?,
                backdrop: row.get(10)?,
                total_episodes: row.get(11)?,
            })
        });
        match res {
            Ok(s) => Ok(Some(s)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn generate_fallback_home(&self) -> anyhow::Result<HomeResponse> {
        let (mut all_movies, total) = self.get_movies(None, None, None, 24, 0)?;
        let top_movies: Vec<MovieSummary> = all_movies.iter().take(10).cloned().collect();
        let (new_series, _) = self.get_movies_list_only(None, Some("tv"), 12, 0)?;
        let (new_movies, _) = self.get_movies_list_only(None, Some("movie"), 12, 0)?;
        if let Ok((anime_movies, _)) = self.get_movies_list_only(Some("Hoạt Hình"), None, 12, 0) {
            for m in anime_movies {
                if !all_movies.iter().any(|existing| existing.slug == m.slug) {
                    all_movies.push(m);
                }
            }
        }
        let hero = top_movies.iter().take(5).cloned().collect();

        let mut genres_set = std::collections::BTreeSet::new();
        for m in &all_movies {
            for g in &m.genres {
                genres_set.insert(g.clone());
            }
        }
        let genres = if genres_set.is_empty() {
            vec![
                "Hành Động".to_string(),
                "Phiêu Lưu".to_string(),
                "Khoa Học Viễn Tưởng".to_string(),
                "Chính Kịch".to_string(),
                "Hài Hước".to_string(),
            ]
        } else {
            genres_set.into_iter().collect()
        };

        Ok(HomeResponse {
            hero,
            top: top_movies,
            new_series,
            new_movies,
            list: all_movies,
            genres,
            total,
            more: total > 24,
            page: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AudioTrack, Episode, Movie, ServerSource, Source, SubtitleTrack};

    #[test]
    fn test_db_crud_and_query() {
        let db = Database::new_in_memory().unwrap();

        let movie = Movie {
            id: None,
            slug: "interstellar".to_string(),
            movie_type: "movie".to_string(),
            title_vi: Some("Hố Đen Tử Thần".to_string()),
            title_en: Some("Interstellar".to_string()),
            year: Some(2014),
            quality: Some("4K UHD".to_string()),
            score: Some(8.7),
            genres: vec!["Sci-Fi".to_string(), "Adventure".to_string()],
            country: Some("US".to_string()),
            poster: Some("https://example.com/poster.jpg".to_string()),
            backdrop: Some("https://example.com/backdrop.jpg".to_string()),
            overview: Some("When Earth becomes uninhabitable...".to_string()),
            total_episodes: Some(1),
            stream: None,
            episodes: vec![Episode {
                id: None,
                movie_slug: "interstellar".to_string(),
                season: 1,
                episode: 1,
                title: Some("Full Movie".to_string()),
                runtime: Some(169),
                still: None,
                sources: vec![Source {
                    label: "Server 1".to_string(),
                    hls_url: "https://film4k.net/api/hls/test/master.m3u8".to_string(),
                    proxy_stream_url: None,
                }],
                servers: vec![ServerSource {
                    id: Some(serde_json::json!("srv-1")),
                    label: "Server VIP 1".to_string(),
                    hls_url: "https://film4k.net/api/hls/test/master.m3u8".to_string(),
                    proxy_stream_url: None,
                    quality: Some("4K".to_string()),
                }],
                subtitles: vec![SubtitleTrack {
                    id: Some(serde_json::json!("sub-vi")),
                    label: "Tiếng Việt".to_string(),
                    lang: Some("vi".to_string()),
                    url: Some("/api/subtitles/interstellar.vtt".to_string()),
                    kind: Some("subtitles".to_string()),
                    is_default: Some(true),
                }],
                audio_tracks: vec![AudioTrack {
                    id: Some(serde_json::json!(0)),
                    label: "ENG (Stereo)".to_string(),
                    lang: Some("en".to_string()),
                    url: None,
                    is_default: Some(true),
                }],
            }],
            servers: vec![ServerSource {
                id: Some(serde_json::json!("srv-1")),
                label: "Server VIP 1".to_string(),
                hls_url: "https://film4k.net/api/hls/test/master.m3u8".to_string(),
                proxy_stream_url: None,
                quality: Some("4K".to_string()),
            }],
            subtitles: vec![SubtitleTrack {
                id: Some(serde_json::json!("sub-vi")),
                label: "Tiếng Việt".to_string(),
                lang: Some("vi".to_string()),
                url: Some("/api/subtitles/interstellar.vtt".to_string()),
                kind: Some("subtitles".to_string()),
                is_default: Some(true),
            }],
            audio_tracks: vec![AudioTrack {
                id: Some(serde_json::json!(0)),
                label: "ENG (Stereo)".to_string(),
                lang: Some("en".to_string()),
                url: None,
                is_default: Some(true),
            }],
        };

        db.upsert_movie(&movie).unwrap();

        let found = db
            .get_movie_by_slug("interstellar")
            .unwrap()
            .expect("Movie should exist");
        assert_eq!(found.title_en.as_deref(), Some("Interstellar"));
        assert_eq!(found.servers.len(), 1);
        assert_eq!(found.servers[0].label, "Server VIP 1");
        assert_eq!(found.subtitles.len(), 1);
        assert_eq!(found.subtitles[0].label, "Tiếng Việt");
        assert_eq!(found.audio_tracks.len(), 1);
        assert_eq!(found.audio_tracks[0].label, "ENG (Stereo)");
        assert_eq!(found.episodes.len(), 1);
        assert_eq!(found.episodes[0].sources[0].label, "Server 1");
        assert_eq!(found.episodes[0].servers.len(), 1);
        assert_eq!(found.episodes[0].servers[0].label, "Server VIP 1");

        let (list, total) = db.get_movies(Some("hố đen"), None, None, 10, 0).unwrap();
        assert_eq!(total, 1);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].slug, "interstellar");

        let (list_genre, total_genre) = db.get_movies(None, Some("Sci-Fi"), None, 10, 0).unwrap();
        assert_eq!(total_genre, 1);
        assert_eq!(list_genre[0].slug, "interstellar");

        let (empty_list, empty_total) = db
            .get_movies(Some("nonexistent_film"), None, None, 10, 0)
            .unwrap();
        assert_eq!(empty_total, 0);
        assert!(empty_list.is_empty());

        // Foreign key cascade check
        assert!(db.delete_movie_by_slug("interstellar").unwrap());
        assert_eq!(db.get_detail_movie_count().unwrap(), 0);
    }

    #[test]
    fn test_seed_master_database_and_verify_movie_configs() {
        let db = Database::new_in_memory().unwrap();
        let seed_path = std::path::Path::new("../film4k_master_database.json");
        if !seed_path.exists() {
            return;
        }

        let inserted = db.seed_from_file(seed_path).unwrap();
        assert_eq!(inserted, 17);

        let spidey = db
            .get_movie_by_slug("spider-man-brand-new-day")
            .unwrap()
            .expect("Spiderman should exist");
        assert_eq!(spidey.servers.len(), 3);
        assert_eq!(spidey.servers[0].label, "Server VIP (4K CDN)");
        assert_eq!(spidey.servers[0].quality.as_deref(), Some("4K"));
        assert_eq!(spidey.servers[1].label, "Server 2 (Dự Phòng)");
        assert_eq!(spidey.servers[2].label, "Server 3 (Direct CDN)");
        // Verify legacy secret.dangducminh.io.vn wrapper is automatically unwrapped
        if let Some(serde_json::Value::String(ref st)) = spidey.stream {
            assert!(!st.contains("secret.dangducminh.io.vn"));
        }
        assert!(spidey
            .servers
            .iter()
            .all(|s| !s.hls_url.contains("secret.dangducminh.io.vn")));

        assert_eq!(spidey.subtitles.len(), 3);
        assert_eq!(spidey.audio_tracks.len(), 3);
    }

    #[test]
    fn test_find_slug_and_update_movie_stream() {
        let db = Database::new_in_memory().unwrap();

        let movie = Movie {
            id: None,
            slug: "spider-man-brand-new-day".to_string(),
            movie_type: "movie".to_string(),
            title_vi: Some("Người Nhện".to_string()),
            title_en: Some("Spider-Man".to_string()),
            year: Some(2026),
            quality: Some("4K".to_string()),
            score: Some(8.5),
            genres: vec!["Action".to_string()],
            country: Some("US".to_string()),
            poster: None,
            backdrop: None,
            overview: None,
            total_episodes: Some(1),
            stream: Some(serde_json::Value::String(
                "https://fiml4k.fun/api/hls/OLD_EXPIRED_TOKEN_12345/master.m3u8".to_string(),
            )),
            episodes: vec![],
            servers: vec![ServerSource {
                id: Some(serde_json::json!("srv-vip")),
                label: "Server VIP (4K CDN)".to_string(),
                hls_url: "https://fiml4k.fun/api/hls/OLD_EXPIRED_TOKEN_12345/master.m3u8"
                    .to_string(),
                proxy_stream_url: None,
                quality: Some("4K".to_string()),
            }],
            subtitles: vec![],
            audio_tracks: vec![],
        };

        db.upsert_movie(&movie).unwrap();

        let slug = db.find_slug_by_stream_url(
            "https://fiml4k.fun/api/hls/OLD_EXPIRED_TOKEN_12345/master.m3u8",
        );
        assert_eq!(slug.as_deref(), Some("spider-man-brand-new-day"));

        let new_url = "https://fiml4k.fun/api/hls/Wjr-5Z8WSYrKNhiOd5cAiDVphbcaBtcUdgaR3nz6nEzPek9X-hZCbJDWS8IFGhKR4ZoQ6ML0l1OXXar0InDk9QJ4a4axA82LdzGZ59H95lI8BHumvDQhQNOdaQ/master.m3u8";
        let updated = db
            .update_movie_stream("spider-man-brand-new-day", new_url)
            .unwrap();
        assert!(updated);

        let reloaded = db
            .get_movie_by_slug("spider-man-brand-new-day")
            .unwrap()
            .unwrap();
        assert_eq!(
            reloaded.stream,
            Some(serde_json::Value::String(new_url.to_string()))
        );
        assert_eq!(reloaded.servers[0].hls_url, new_url);
        assert!(reloaded.servers[0]
            .proxy_stream_url
            .as_ref()
            .unwrap()
            .contains("https%3A%2F%2Ffiml4k.fun"));
        assert!(!reloaded.servers[0]
            .proxy_stream_url
            .as_ref()
            .unwrap()
            .contains("secret.dangducminh.io.vn"));

        let slug_new = db.find_slug_by_stream_url(new_url);
        assert_eq!(slug_new.as_deref(), Some("spider-man-brand-new-day"));
    }

    #[test]
    fn test_schema_migrations_and_versioning() {
        let db = Database::new_in_memory().unwrap();
        let conn = db.conn.lock().unwrap();

        let mut stmt = conn
            .prepare("SELECT version, name FROM schema_migrations ORDER BY version")
            .unwrap();
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .filter_map(Result::ok)
            .collect();

        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0], (1, "base_schema".to_string()));
        assert_eq!(rows[1], (2, "extra_json_columns".to_string()));
        assert_eq!(rows[2], (3, "playlist_cache_and_index_cleanup".to_string()));
        assert_eq!(rows[3], (4, "crawler_leases".to_string()));
        assert_eq!(rows[4], (5, "admin_task_logs".to_string()));
        assert_eq!(rows[5], (6, "perf_composite_indexes".to_string()));

        let movie_cols = Database::get_column_names(&conn, "movies").unwrap();
        assert!(movie_cols.contains(&"servers_json".to_string()));
        assert!(movie_cols.contains(&"subtitles_json".to_string()));
        assert!(movie_cols.contains(&"audio_tracks_json".to_string()));
        assert!(movie_cols.contains(&"views".to_string()));

        let ep_cols = Database::get_column_names(&conn, "episodes").unwrap();
        assert!(ep_cols.contains(&"servers_json".to_string()));
        assert!(ep_cols.contains(&"subtitles_json".to_string()));
        assert!(ep_cols.contains(&"audio_tracks_json".to_string()));

        // Verify v6 composite indexes exist and are chosen by SQLite query planner
        let mut idx_stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index'")
            .unwrap();
        let indexes: Vec<String> = idx_stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        for expected in [
            "idx_movies_type_year_score",
            "idx_movies_year_score",
            "idx_movies_updated_at",
            "idx_episodes_movie_season_ep",
        ] {
            assert!(
                indexes.iter().any(|name| name == expected),
                "Missing expected index: {}",
                expected
            );
        }

        let plan_type: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT id, slug FROM movies WHERE movie_type = 'tv' ORDER BY year DESC, score DESC, id DESC LIMIT 12",
                [],
                |row| row.get(3),
            )
            .unwrap();
        assert!(
            plan_type.contains("idx_movies_type_year_score"),
            "Expected idx_movies_type_year_score in query plan, got: {}",
            plan_type
        );

        let plan_ep: String = conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT id FROM episodes WHERE movie_slug = 'friends' ORDER BY season ASC, episode ASC",
                [],
                |row| row.get(3),
            )
            .unwrap();
        assert!(
            plan_ep.contains("idx_episodes_movie_season_ep"),
            "Expected idx_episodes_movie_season_ep in query plan, got: {}",
            plan_ep
        );
    }

    #[test]
    fn admin_logs_are_durable_and_paginated_without_fake_empty_success() {
        let db = Database::new_in_memory().unwrap();
        db.insert_admin_log("info", "one").unwrap();
        db.insert_admin_log("warn", "two").unwrap();
        db.insert_admin_log("error", "three").unwrap();
        let (latest, has_more) = db.get_admin_logs(None, None, 2).unwrap();
        assert!(has_more);
        assert_eq!(
            latest.iter().map(|row| row.3.as_str()).collect::<Vec<_>>(),
            vec!["two", "three"]
        );
        let (older, has_more) = db.get_admin_logs(None, Some(latest[0].0), 2).unwrap();
        assert!(!has_more);
        assert_eq!(
            older.iter().map(|row| row.3.as_str()).collect::<Vec<_>>(),
            vec!["one"]
        );
        assert_eq!(db.get_all_admin_logs().unwrap().len(), 3);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn blocking_database_work_does_not_block_tokio_executor() {
        let db = Database::new_in_memory().unwrap();
        let task = tokio::spawn(async move {
            db.run_blocking(|| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                Ok(())
            })
            .await
        });
        tokio::time::timeout(
            std::time::Duration::from_millis(30),
            tokio::time::sleep(std::time::Duration::from_millis(5)),
        )
        .await
        .expect("Tokio timer must progress while SQLite work is in the blocking pool");
        assert!(
            !task.is_finished(),
            "blocking closure should still be running in the blocking pool"
        );
        task.await.unwrap().unwrap();
    }

    #[test]
    fn test_crawler_lease_monotonic_fencing_and_takeover() {
        let db = Database::new_in_memory().unwrap();

        let token1 = db.acquire_crawler_lease("crawler_main", "owner_a", 60).unwrap();
        assert_eq!(token1, Some(1));

        let token1_again = db.acquire_crawler_lease("crawler_main", "owner_a", 60).unwrap();
        assert_eq!(token1_again, None);

        let token_b_fail = db.acquire_crawler_lease("crawler_main", "owner_b", 60).unwrap();
        assert_eq!(token_b_fail, None);

        db.release_crawler_lease("crawler_main", "owner_a", 1).unwrap();

        let (owner, fence, expires_at) = db.get_crawler_lease("crawler_main").unwrap().unwrap();
        assert_eq!(owner, "owner_a");
        assert_eq!(fence, 1);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert!(expires_at < now);

        let token_b = db.acquire_crawler_lease("crawler_main", "owner_b", 60).unwrap();
        assert_eq!(token_b, Some(2));

        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "UPDATE crawler_leases SET expires_at = ?1 WHERE name = 'crawler_main'",
                rusqlite::params![now - 10],
            )
            .unwrap();
        }
        let token_c = db.acquire_crawler_lease("crawler_main", "owner_c", 60).unwrap();
        assert_eq!(token_c, Some(3));

        let movie = Movie {
            id: None,
            slug: "test-fenced-movie".to_string(),
            movie_type: "movie".to_string(),
            title_vi: Some("Phim Test Fenced".to_string()),
            title_en: Some("Test Fenced Movie".to_string()),
            year: Some(2026),
            quality: Some("HD".to_string()),
            score: Some(8.0),
            genres: vec!["Action".to_string()],
            country: Some("US".to_string()),
            poster: None,
            backdrop: None,
            overview: None,
            total_episodes: Some(1),
            stream: Some(serde_json::Value::String(
                "https://example.com/stream.m3u8".to_string(),
            )),
            episodes: vec![],
            servers: vec![],
            subtitles: vec![],
            audio_tracks: vec![],
        };

        assert!(db.upsert_movie_with_fence(&movie, "owner_a", 1).is_err());
        assert!(db.upsert_movie_with_fence(&movie, "owner_c", 3).is_ok());

        let retrieved = db.get_movie_by_slug("test-fenced-movie").unwrap();
        assert_eq!(
            retrieved.unwrap().title_en,
            Some("Test Fenced Movie".to_string())
        );
    }

    #[test]
    fn test_crawler_fence_across_independent_connections() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir()
            .join(format!("webproxy-crawler-fence-{}-{unique}.db", std::process::id()));
        let db_a = Database::new(&path).unwrap();
        let db_b = Database::new(&path).unwrap();
        let movie: Movie =
            serde_json::from_value(serde_json::json!({"slug": "fence-two-connections"})).unwrap();

        assert_eq!(
            db_a.acquire_crawler_lease("crawler_main", "first", 60)
                .unwrap(),
            Some(1)
        );
        assert_eq!(
            db_b.acquire_crawler_lease("crawler_main", "second", 60)
                .unwrap(),
            None
        );
        db_a.upsert_movie_with_fence(&movie, "first", 1).unwrap();

        db_a.release_crawler_lease("crawler_main", "first", 1)
            .unwrap();
        assert_eq!(
            db_b.acquire_crawler_lease("crawler_main", "second", 60)
                .unwrap(),
            Some(2)
        );
        assert!(db_a.upsert_movie_with_fence(&movie, "first", 1).is_err());
        assert!(
            db_a.save_home_cache_with_fence(&HomeResponse::default(), "first", 1)
                .is_err()
        );
        db_b.upsert_movie_with_fence(&movie, "second", 2).unwrap();
        db_b.save_home_cache_with_fence(&HomeResponse::default(), "second", 2)
            .unwrap();
        assert!(db_a
            .get_movie_by_slug("fence-two-connections")
            .unwrap()
            .is_some());

        drop(db_a);
        drop(db_b);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn test_file_read_pool_does_not_wait_for_writer_mutex() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir()
            .join(format!("webproxy-read-pool-{}-{unique}.db", std::process::id()));
        let db = Database::new(&path).unwrap();
        assert_eq!(db.readers.len(), 4);
        let writer = db.conn.lock().unwrap();
        let reader_db = db.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let _ = sender.send(reader_db.get_stats());
        });
        let result = receiver.recv_timeout(std::time::Duration::from_secs(1));
        drop(writer);
        reader.join().unwrap();
        assert!(result.unwrap().is_ok());
        drop(db);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn test_playlist_cache_cleanup_and_expiry() {
        let db = Database::new_in_memory().unwrap();

        db.save_playlist_cache("active_key", "playlist content active", 3600)
            .unwrap();
        db.save_playlist_cache("expired_key", "playlist content expired", 0)
            .unwrap();

        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "UPDATE playlist_cache SET expires_at = 1 WHERE cache_key = 'expired_key'",
                [],
            )
            .unwrap();
        }

        assert!(db.get_playlist_cache("active_key").unwrap().is_some());
        assert!(db.get_playlist_cache("expired_key").unwrap().is_none());

        let deleted = db.cleanup_expired_playlist_cache().unwrap();
        assert_eq!(deleted, 1);

        assert!(db.get_playlist_cache("active_key").unwrap().is_some());
    }
}
