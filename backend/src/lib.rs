pub mod admin;
pub mod crawler;
pub mod db;
pub mod models;
pub mod playlist_cache;
pub mod proxy;

use axum::{
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Json, Response},
    routing::{get, post, put},
    Router,
};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, RwLock};
use std::time::{Instant, SystemTime};
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::CompressionLevel;
use tracing::error;

use crate::crawler::CrawlerService;
use crate::db::Database;
use crate::models::{MoviesQuery, MoviesResponse};
use crate::proxy::{build_safe_http_client, handle_stream_proxy};
pub use admin::AdminService;
pub use playlist_cache::{
    handle_stream_file, handle_stream_file_ep, handle_stream_master, handle_stream_master_ep,
    handle_stream_sub, handle_stream_sub_ep, PlaylistCache, PlaylistCacheService, StreamParams,
};

fn resolve_frontend_dist() -> PathBuf {
    let mut dist_dirs = Vec::new();
    if let Ok(static_env) = std::env::var("STATIC_DIR") {
        if !static_env.trim().is_empty() {
            dist_dirs.push(PathBuf::from(static_env));
        }
    }
    dist_dirs.extend([
        PathBuf::from("frontend/dist"),
        PathBuf::from("../frontend/dist"),
        PathBuf::from("dist"),
        PathBuf::from("/app/frontend/dist"),
    ]);

    for candidate in &dist_dirs {
        if candidate.join("index.html").is_file() || candidate.exists() {
            return candidate.clone();
        }
    }
    PathBuf::from("frontend/dist")
}

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub crawler: CrawlerService,
    pub playlist_cache: PlaylistCacheService,
    pub admin: AdminService,
    pub http_client: reqwest::Client,
    pub frontend_dist: PathBuf,
}

impl AppState {
    pub fn new(db: Database, crawler: CrawlerService) -> Self {
        let http_client = build_safe_http_client(15);

        Self {
            db,
            crawler,
            playlist_cache: PlaylistCacheService::default(),
            admin: AdminService::new(),
            http_client,
            frontend_dist: resolve_frontend_dist(),
        }
    }

    pub fn with_playlist_cache(mut self, playlist_cache: PlaylistCacheService) -> Self {
        self.playlist_cache = playlist_cache;
        self
    }

    pub fn with_admin(mut self, admin: AdminService) -> Self {
        self.admin = admin;
        self
    }

    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.http_client = client;
        self
    }
}

pub fn create_app(state: AppState) -> Router {
    let api_routes = Router::new()
        .route("/health", get(health_check))
        .route("/health/live", get(health_live_handler))
        .route("/health/ready", get(health_ready_handler))
        .route("/home", get(get_home))
        .route("/movies", get(list_movies))
        .route("/filters", get(get_filters))
        .route("/movies/by-slugs", get(get_movies_by_slugs_handler))
        .route("/movies/:slug", get(get_movie))
        .route("/movies/:slug/recommendations", get(get_movie_recommendations))
        .route("/movies/:slug/related", get(get_movie_recommendations))
        .route("/search/suggest", get(search_suggest))
        .route("/proxy/stream", get(handle_stream_proxy))
        .route("/proxy/image", get(proxy::handle_image_proxy))
        .route("/stream/:slug/master.m3u8", get(handle_stream_master))
        .route(
            "/stream/:slug/ep/:ep/master.m3u8",
            get(handle_stream_master_ep),
        )
        .route("/stream/:slug/ep/:ep/sub/:file", get(handle_stream_sub_ep))
        .route("/stream/:slug/ep/:ep/:file", get(handle_stream_file_ep))
        .route("/stream/:slug/sub/:file", get(handle_stream_sub))
        .route("/stream/:slug/:file", get(handle_stream_file))
        .route("/crawler/status", get(get_crawler_status))
        .route("/admin/login", post(admin::admin_login))
        .route("/admin/logout", post(admin::admin_logout))
        .route("/admin/stats", get(admin::admin_stats))
        .route(
            "/admin/movies",
            get(admin::admin_movies).post(admin::admin_create_movie),
        )
        .route(
            "/admin/movies/:slug",
            put(admin::admin_update_movie).delete(admin::admin_delete_movie),
        )
        .route(
            "/admin/logs",
            get(admin::admin_logs).post(admin::admin_log_write),
        )
        .route("/admin/logs/export", get(admin::admin_logs_export))
        .route("/admin/crawler/start", post(admin::admin_crawler_start))
        .route("/admin/crawler/update", post(admin::admin_crawler_update))
        .route("/admin/crawler/warmup", post(admin::admin_crawler_warmup))
        .route("/admin/crawler/trigger", post(admin::admin_crawler_trigger))
        .route("/admin/crawler/stop", post(admin::admin_crawler_stop))
        .route("/admin/cache/clear", post(admin::admin_cache_clear))
        .route(
            "/admin/cache/clear/:slug",
            post(admin::admin_cache_clear_slug),
        )
        .layer(DefaultBodyLimit::max(256 * 1024));

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin: &axum::http::HeaderValue, _req| {
            origin.to_str().is_ok_and(is_allowed_cors_origin)
        }))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::HEAD,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::ACCEPT,
            header::RANGE,
            header::ORIGIN,
            header::COOKIE,
        ])
        .expose_headers([header::ETAG, HeaderName::from_static("server-timing")])
        .allow_credentials(true);

    let compression_predicate = SizeAbove::new(128)
        .and(NotForContentType::IMAGES)
        .and(NotForContentType::const_new("video/"))
        .and(NotForContentType::const_new("audio/"))
        .and(NotForContentType::const_new("application/octet-stream"))
        .and(NotForContentType::const_new("application/x-ndjson"));

    let compression = CompressionLayer::new()
        .br(true)
        .gzip(true)
        .deflate(true)
        .quality(CompressionLevel::Precise(4))
        .compress_when(compression_predicate);

    let index_file = state.frontend_dist.join("index.html");
    let serve_dir = ServeDir::new(&state.frontend_dist).not_found_service(ServeFile::new(index_file));

    Router::new()
        .nest("/api", api_routes)
        .route("/health", get(health_check))
        .route("/health/live", get(health_live_handler))
        .route("/health/ready", get(health_ready_handler))
        .route("/proxy/image", get(proxy::handle_image_proxy))
        .route("/stream/:slug/master.m3u8", get(handle_stream_master))
        .route(
            "/stream/:slug/ep/:ep/master.m3u8",
            get(handle_stream_master_ep),
        )
        .route("/stream/:slug/ep/:ep/sub/:file", get(handle_stream_sub_ep))
        .route("/stream/:slug/ep/:ep/:file", get(handle_stream_file_ep))
        .route("/stream/:slug/sub/:file", get(handle_stream_sub))
        .route("/stream/:slug/:file", get(handle_stream_file))
        .route("/", get(root_handler))
        .route("/movie/:slug", get(spa_page_handler))
        .route("/movie/:slug/*rest", get(spa_page_handler))
        .route("/watch/:slug", get(spa_page_handler))
        .route("/watch/:slug/:ep", get(spa_page_handler))
        .route("/phim/:slug", get(spa_page_handler))
        .route("/phim/:slug/*rest", get(spa_page_handler))
        .route("/xem-phim/:slug", get(spa_page_handler))
        .route("/xem-phim/:slug/:ep", get(spa_page_handler))
        .route("/danh-sach/:slug", get(spa_page_handler))
        .route("/the-loai/:slug", get(spa_page_handler))
        .route("/quoc-gia/:slug", get(spa_page_handler))
        .route("/nam-phat-hanh/:year", get(spa_page_handler))
        .route("/tim-kiem", get(spa_page_handler))
        .route("/yeu-thich", get(spa_page_handler))
        .route("/lich-su", get(spa_page_handler))
        .route("/explore", get(spa_page_handler))
        .route("/genres", get(spa_page_handler))
        .route("/television", get(spa_page_handler))
        .route("/sports", get(spa_page_handler))
        .route("/mylist", get(spa_page_handler))
        .route("/admin", get(spa_page_handler))
        .route("/admin/*rest", get(spa_page_handler))
        .fallback_service(serve_dir)
        .layer(middleware::from_fn(apply_cache_headers))
        .layer(compression)
        .layer(cors)
        .with_state(state)
}

fn is_local_dev_origin(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    for prefix in [
        "http://localhost",
        "https://localhost",
        "http://127.0.0.1",
        "https://127.0.0.1",
        "http://[::1]",
        "https://[::1]",
    ] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.is_empty()
                || (rest.starts_with(':')
                    && rest.len() > 1
                    && rest[1..].chars().all(|c| c.is_ascii_digit()))
            {
                return true;
            }
        }
    }
    false
}

fn is_allowed_cors_origin_with_config(
    origin: &str,
    allowed_origins_env: Option<&str>,
    site_url_env: Option<&str>,
) -> bool {
    let orig = origin.trim().trim_end_matches('/');
    if orig.is_empty() {
        return false;
    }
    if let Some(extra) = allowed_origins_env {
        if !extra.trim().is_empty() {
            return extra
                .split(',')
                .any(|o| o.trim().trim_end_matches('/').eq_ignore_ascii_case(orig));
        }
    }
    if is_local_dev_origin(orig) {
        return true;
    }
    if let Some(site_url) = site_url_env {
        let trimmed = site_url.trim().trim_end_matches('/');
        if !trimmed.is_empty() && trimmed.eq_ignore_ascii_case(orig) {
            return true;
        }
    }
    false
}

fn is_allowed_cors_origin(origin: &str) -> bool {
    let allowed_env = std::env::var("ALLOWED_FRONTEND_ORIGINS").ok();
    let site_env = std::env::var("SITE_URL")
        .ok()
        .or_else(|| std::env::var("PUBLIC_SITE_URL").ok());
    is_allowed_cors_origin_with_config(origin, allowed_env.as_deref(), site_env.as_deref())
}

fn cache_control_policy_for_path(path: &str) -> Option<&'static str> {
    if path.starts_with("/assets/") {
        Some("public, max-age=31536000, immutable")
    } else if path == "/index.html" || path == "/sw.js" {
        Some("no-cache")
    } else if path == "/manifest.json"
        || path.starts_with("/logo")
        || path.starts_with("/favicon")
        || path.starts_with("/icons/")
    {
        Some("public, max-age=86400")
    } else if path.starts_with("/api/admin") {
        Some("no-store, private")
    } else if path == "/api/home"
        || path == "/api/movies"
        || path == "/api/filters"
        || path == "/api/search/suggest"
        || path.starts_with("/api/movies/")
        || path.starts_with("/api/movie/")
    {
        Some("public, max-age=30, stale-while-revalidate=120")
    } else {
        None
    }
}

fn etags_weak_match(if_none_match: &str, response_etag: &str) -> bool {
    fn norm(tag: &str) -> &str {
        let t = tag.trim();
        t.strip_prefix("W/")
            .or_else(|| t.strip_prefix("w/"))
            .unwrap_or(t)
    }
    let target = norm(response_etag);
    if_none_match.split(',').any(|candidate| {
        let c = candidate.trim();
        c == "*" || norm(c) == target
    })
}

async fn apply_cache_headers(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let if_none_match = req
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let mut resp = next.run(req).await;

    if path.starts_with("/api/admin") {
        resp.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store, private"),
        );
        return resp;
    }

    if (method == Method::GET || method == Method::HEAD) && resp.status() == StatusCode::OK {
        if let Some(policy) = cache_control_policy_for_path(&path) {
            resp.headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static(policy));
        }
        if path.starts_with("/assets/") && !resp.headers().contains_key(header::ETAG) {
            let etag_val = format!("W/\"{}\"", path.rsplit('/').next().unwrap_or("asset"));
            if let Ok(hv) = HeaderValue::from_str(&etag_val) {
                resp.headers_mut().insert(header::ETAG, hv);
            }
        }
        if let (Some(req_etag), Some(resp_etag)) = (
            if_none_match.as_deref(),
            resp.headers()
                .get(header::ETAG)
                .and_then(|v| v.to_str().ok()),
        ) {
            if etags_weak_match(req_etag, resp_etag) {
                *resp.status_mut() = StatusCode::NOT_MODIFIED;
                resp.headers_mut().remove(header::CONTENT_LENGTH);
                resp.headers_mut().remove(header::CONTENT_TYPE);
                *resp.body_mut() = axum::body::Body::empty();
            }
        }
    }

    resp
}

#[derive(Debug, serde::Deserialize, Default)]
#[serde(default)]
pub struct RootQuery {
    pub url: Option<String>,
    pub keep_cdn: Option<String>,
    pub slug: Option<String>,
    pub ep: Option<i32>,
    pub season: Option<i32>,
    pub server: Option<usize>,
}

pub async fn health_live_handler() -> (StatusCode, axum::Json<serde_json::Value>) {
    (
        StatusCode::OK,
        axum::Json(serde_json::json!({
            "status": "alive"
        })),
    )
}

fn readiness_gate(
    build_commit: &str,
    db_healthy: bool,
    assets_ready: bool,
    scheduler_healthy: bool,
) -> bool {
    !build_commit.trim().is_empty()
        && !build_commit.trim().eq_ignore_ascii_case("unknown")
        && db_healthy
        && assets_ready
        && scheduler_healthy
}

pub async fn health_ready_handler(
    State(state): State<AppState>,
) -> (StatusCode, axum::Json<serde_json::Value>) {
    let build_commit = option_env!("BUILD_COMMIT").unwrap_or("unknown");
    let build_identity_ready =
        !build_commit.trim().is_empty() && !build_commit.trim().eq_ignore_ascii_case("unknown");
    let assets_ready = build_identity_ready
        && (state.frontend_dist.join("index.html").is_file()
            || std::path::Path::new("frontend/dist/index.html").is_file());
    let scheduler_healthy = state.crawler.scheduler_is_healthy();
    let db = state.db.clone();
    match state.db.run_read_blocking(move || db.check_health()).await {
        Ok((migration_count, is_healthy))
            if readiness_gate(build_commit, is_healthy, assets_ready, scheduler_healthy) =>
        {
            (
                StatusCode::OK,
                axum::Json(serde_json::json!({
                    "status": "ready",
                    "ready": true,
                    "migrations_applied": migration_count,
                    "commit": build_commit,
                    "background_scheduler": "healthy"
                })),
            )
        }
        Ok((migration_count, _)) => (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({
                "status": "unhealthy",
                "ready": false,
                "reason": if !build_identity_ready {
                    "Build identity unavailable"
                } else if !assets_ready {
                    "Static assets unavailable"
                } else if !scheduler_healthy {
                    "Required background scheduler unavailable"
                } else {
                    "Database schema unavailable"
                },
                "background_scheduler": if scheduler_healthy { "healthy" } else { "unavailable" },
                "migrations_applied": migration_count
            })),
        ),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({
                "status": "unhealthy",
                "ready": false,
                "reason": "Database unavailable"
            })),
        ),
    }
}

pub async fn health_check(State(state): State<AppState>) -> Response {
    let db = state.db.clone();
    let assets_ok = option_env!("BUILD_COMMIT").is_none()
        || state.frontend_dist.join("index.html").is_file()
        || std::path::Path::new("frontend/dist/index.html").is_file();
    match state.db.run_read_blocking(move || db.check_health()).await {
        Ok((_, is_healthy)) if is_healthy && assets_ok => (StatusCode::OK, "OK").into_response(),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Degraded: Database unhealthy",
        )
            .into_response(),
    }
}

#[derive(Clone)]
struct CachedIndexHtml {
    path: PathBuf,
    modified: Option<SystemTime>,
    content: Arc<String>,
    etag: HeaderValue,
}

static INDEX_HTML_CACHE: LazyLock<RwLock<Option<CachedIndexHtml>>> =
    LazyLock::new(|| RwLock::new(None));

fn compute_weak_etag(bytes: &[u8]) -> HeaderValue {
    let digest = Sha256::digest(bytes);
    let hex_prefix: String = digest.iter().take(8).map(|b| format!("{:02x}", b)).collect();
    HeaderValue::from_str(&format!("W/\"{}\"", hex_prefix))
        .unwrap_or_else(|_| HeaderValue::from_static("W/\"0\""))
}

pub async fn spa_page_handler(State(state): State<AppState>) -> axum::response::Response {
    let candidate_paths = [
        state.frontend_dist.join("index.html"),
        PathBuf::from("/app/frontend/dist/index.html"),
        PathBuf::from("../frontend/dist/index.html"),
        PathBuf::from("frontend/dist/index.html"),
        PathBuf::from("dist/index.html"),
    ];

    for path in &candidate_paths {
        let Ok(meta) = tokio::fs::metadata(path).await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().ok();
        {
            let guard = INDEX_HTML_CACHE.read().unwrap_or_else(|e| e.into_inner());
            if let Some(ref cached) = *guard {
                if &cached.path == path && cached.modified == modified {
                    let mut resp = (
                        StatusCode::OK,
                        [
                            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                            (header::CACHE_CONTROL, "no-cache"),
                        ],
                        cached.content.as_str().to_owned(),
                    )
                        .into_response();
                    resp.headers_mut().insert(header::ETAG, cached.etag.clone());
                    return resp;
                }
            }
        }

        if let Ok(content) = tokio::fs::read_to_string(path).await {
            let etag = compute_weak_etag(content.as_bytes());
            let arc_content = Arc::new(content.clone());
            {
                let mut guard = INDEX_HTML_CACHE.write().unwrap_or_else(|e| e.into_inner());
                *guard = Some(CachedIndexHtml {
                    path: path.clone(),
                    modified,
                    content: arc_content,
                    etag: etag.clone(),
                });
            }
            let mut resp = (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                content,
            )
                .into_response();
            resp.headers_mut().insert(header::ETAG, etag);
            return resp;
        }
    }

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        "<h1>Film4k Cinema</h1><p>Frontend SPA will serve here once built.</p>",
    )
        .into_response()
}

pub async fn root_handler(
    State(state): State<AppState>,
    Query(query): Query<RootQuery>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    if let Some(ref url) = query.url {
        if !url.trim().is_empty() {
            let proxy_query = proxy::ProxyQuery {
                url: url.clone(),
                keep_cdn: query.keep_cdn.clone(),
                slug: query.slug.clone(),
                ep: query.ep,
                season: query.season,
                server: query.server,
            };
            return handle_stream_proxy(State(state), Query(proxy_query), headers)
                .await
                .into_response();
        }
    }

    spa_page_handler(State(state)).await
}

pub async fn list_movies(
    State(state): State<AppState>,
    Query(query): Query<MoviesQuery>,
) -> Result<Json<MoviesResponse>, (StatusCode, String)> {
    let limit = query.limit.unwrap_or(24).clamp(1, 100);
    let offset = query.offset.unwrap_or_else(|| {
        if let Some(p) = query.page {
            (p.max(1) - 1) * limit
        } else {
            0
        }
    });

    let db = state.db.clone();
    match state
        .db
        .run_read_blocking(move || db.get_movies_filtered(&query))
        .await
    {
        Ok((movies, total)) => Ok(Json(MoviesResponse {
            movies,
            total,
            limit: limit as i64,
            offset: offset as i64,
        })),
        Err(err) => {
            error!("Database error in list_movies: {}", err);
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal database error".to_string(),
            ))
        }
    }
}

pub async fn search_suggest(
    State(state): State<AppState>,
    Query(query): Query<models::SearchSuggestQuery>,
) -> Result<Json<models::SearchSuggestResponse>, (StatusCode, String)> {
    let q = query.q.unwrap_or_default();
    let db = state.db.clone();
    match state
        .db
        .run_read_blocking(move || db.search_suggest(&q, 6))
        .await
    {
        Ok(results) => Ok(Json(models::SearchSuggestResponse { results })),
        Err(err) => {
            error!("Database error in search_suggest: {}", err);
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal database error".to_string(),
            ))
        }
    }
}

pub async fn get_movies_by_slugs_handler(
    State(state): State<AppState>,
    Query(query): Query<models::BySlugsQuery>,
) -> Result<Json<models::BySlugsResponse>, (StatusCode, String)> {
    let slugs_str = query.slugs.unwrap_or_default();
    let slugs: Vec<String> = slugs_str
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    if slugs.is_empty() {
        return Ok(Json(models::BySlugsResponse { movies: Vec::new() }));
    }

    let db = state.db.clone();
    match state
        .db
        .run_read_blocking(move || db.get_movies_by_slugs(&slugs))
        .await
    {
        Ok(movies) => Ok(Json(models::BySlugsResponse { movies })),
        Err(err) => {
            error!("Database error in get_movies_by_slugs_handler: {}", err);
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal database error".to_string(),
            ))
        }
    }
}

pub async fn get_movie_recommendations(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Json<models::RecommendationsResponse>, (StatusCode, String)> {
    let db = state.db.clone();
    match state
        .db
        .run_read_blocking(move || db.get_recommendations(&slug, 12))
        .await
    {
        Ok(recommendations) => Ok(Json(models::RecommendationsResponse { recommendations })),
        Err(err) => {
            error!("Database error in get_movie_recommendations: {}", err);
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal database error".to_string(),
            ))
        }
    }
}

pub async fn get_movie(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<Response, (StatusCode, String)> {
    let start = Instant::now();
    let db = state.db.clone();
    let slug_owned = slug.clone();
    match state
        .db
        .run_read_blocking(move || db.get_movie_by_slug(&slug_owned))
        .await
    {
        Ok(Some(movie)) => {
            let db_ms = start.elapsed().as_secs_f64() * 1000.0;
            let body_bytes = serde_json::to_vec(&movie).map_err(|err| {
                error!("Serialization error in get_movie: {}", err);
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal serialization error".to_string(),
                )
            })?;
            let etag = compute_weak_etag(&body_bytes);
            let mut resp = Response::new(axum::body::Body::from(body_bytes));
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            resp.headers_mut().insert(header::ETAG, etag);
            let timing = format!("db;desc=\"sqlite_movie\";dur={:.2}", db_ms);
            if let Ok(hv) = HeaderValue::from_str(&timing) {
                resp.headers_mut()
                    .insert(header::HeaderName::from_static("server-timing"), hv);
            }
            Ok(resp)
        }
        Ok(None) => Err((StatusCode::NOT_FOUND, format!("Movie not found: {}", slug))),
        Err(err) => {
            error!("Database error in get_movie: {}", err);
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal database error".to_string(),
            ))
        }
    }
}

pub async fn get_filters(State(state): State<AppState>) -> Response {
    let start = Instant::now();
    let (home, source) = match state.crawler.get_home_with_source().await {
        Ok(res) => res,
        Err(err) => {
            error!("Database error in get_filters: {}", err);
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "Filters temporarily unavailable",
            )
                .into_response();
        }
    };
    let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
    let body_bytes = match serde_json::to_vec(&serde_json::json!({
        "genres": home.genres,
        "total": home.total
    })) {
        Ok(b) => b,
        Err(err) => {
            error!("Serialization error in get_filters: {}", err);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal serialization error",
            )
                .into_response();
        }
    };
    let etag = compute_weak_etag(&body_bytes);
    let mut resp = Response::new(axum::body::Body::from(body_bytes));
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    resp.headers_mut().insert(header::ETAG, etag);
    let timing = format!("cache;desc=\"filters_{}\";dur={:.2}", source, dur_ms);
    if let Ok(hv) = HeaderValue::from_str(&timing) {
        resp.headers_mut()
            .insert(header::HeaderName::from_static("server-timing"), hv);
    }
    resp
}

pub async fn get_home(State(state): State<AppState>) -> Response {
    let start = Instant::now();
    let (home, source) = match state.crawler.get_home_with_source().await {
        Ok(res) => res,
        Err(err) => {
            error!("Database error in get_home: {}", err);
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "Catalog temporarily unavailable",
            )
                .into_response();
        }
    };
    let dur_ms = start.elapsed().as_secs_f64() * 1000.0;
    let body_bytes = match serde_json::to_vec(&home) {
        Ok(b) => b,
        Err(err) => {
            error!("Serialization error in get_home: {}", err);
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal serialization error",
            )
                .into_response();
        }
    };
    let etag = compute_weak_etag(&body_bytes);
    let mut resp = Response::new(axum::body::Body::from(body_bytes));
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    resp.headers_mut().insert(header::ETAG, etag);
    let timing = format!("cache;desc=\"{}\";dur={:.2}", source, dur_ms);
    if let Ok(hv) = HeaderValue::from_str(&timing) {
        resp.headers_mut()
            .insert(header::HeaderName::from_static("server-timing"), hv);
    }
    resp
}

pub async fn get_crawler_status(
    State(state): State<AppState>,
) -> Result<Json<crawler::CrawlerStatus>, (StatusCode, String)> {
    let crawler = state.crawler.clone();
    match tokio::task::spawn_blocking(move || crawler.get_public_status()).await {
        Ok(status) => Ok(Json(status)),
        Err(err) => {
            error!("Failed to read crawler status: {}", err);
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "Crawler status temporarily unavailable".to_string(),
            ))
        }
    }
}

pub async fn trigger_crawler(State(state): State<AppState>) -> Json<serde_json::Value> {
    let triggered = state.crawler.trigger_sync();
    Json(serde_json::json!({
        "success": triggered,
        "message": if triggered { "Crawler sync triggered in background" } else { "Crawler is already running" }
    }))
}

#[cfg(test)]
mod readiness_tests {
    use super::{
        cache_control_policy_for_path, etags_weak_match, is_allowed_cors_origin_with_config,
        readiness_gate,
    };

    #[test]
    fn readiness_fails_closed_without_identity_or_background_scheduler() {
        assert!(!readiness_gate("unknown", true, true, true));
        assert!(!readiness_gate(" UNKNOWN ", true, true, true));
        assert!(!readiness_gate("abc123", true, true, false));
        assert!(!readiness_gate("abc123", true, false, true));
        assert!(readiness_gate("abc123", true, true, true));
    }

    #[test]
    fn cors_fails_closed_for_arbitrary_https_origins() {
        assert!(is_allowed_cors_origin_with_config(
            "http://localhost:5173",
            None,
            None
        ));
        assert!(is_allowed_cors_origin_with_config(
            "http://127.0.0.1:8090",
            None,
            None
        ));
        assert!(!is_allowed_cors_origin_with_config(
            "https://untrusted-site.example",
            None,
            None
        ));
        assert!(is_allowed_cors_origin_with_config(
            "https://cinema.example.com",
            None,
            Some("https://cinema.example.com/")
        ));
        assert!(is_allowed_cors_origin_with_config(
            "https://app.example.com",
            Some("https://app.example.com, https://admin.example.com"),
            None
        ));
        assert!(!is_allowed_cors_origin_with_config(
            "https://evil.example.com",
            Some("https://app.example.com"),
            None
        ));
    }

    #[test]
    fn cache_control_policies_and_weak_etag_matching() {
        assert_eq!(
            cache_control_policy_for_path("/assets/index-abc123.js"),
            Some("public, max-age=31536000, immutable")
        );
        assert_eq!(
            cache_control_policy_for_path("/logo-64.png"),
            Some("public, max-age=86400")
        );
        assert_eq!(
            cache_control_policy_for_path("/favicon.ico"),
            Some("public, max-age=86400")
        );
        assert_eq!(
            cache_control_policy_for_path("/icons/icon-192.png"),
            Some("public, max-age=86400")
        );
        assert_eq!(
            cache_control_policy_for_path("/manifest.json"),
            Some("public, max-age=86400")
        );
        assert_eq!(cache_control_policy_for_path("/index.html"), Some("no-cache"));
        assert_eq!(cache_control_policy_for_path("/sw.js"), Some("no-cache"));
        assert_eq!(
            cache_control_policy_for_path("/api/home"),
            Some("public, max-age=30, stale-while-revalidate=120")
        );
        assert_eq!(
            cache_control_policy_for_path("/api/movies/interstellar"),
            Some("public, max-age=30, stale-while-revalidate=120")
        );
        assert_eq!(
            cache_control_policy_for_path("/api/admin/stats"),
            Some("no-store, private")
        );
        assert!(etags_weak_match("W/\"abc123\"", "W/\"abc123\""));
        assert!(etags_weak_match("\"abc123\"", "W/\"abc123\""));
        assert!(etags_weak_match("W/\"other\", \"abc123\"", "W/\"abc123\""));
        assert!(!etags_weak_match("W/\"different\"", "W/\"abc123\""));
    }
}
