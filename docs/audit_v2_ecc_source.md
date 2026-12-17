# Round 2 Full-Repo ECC Source Code Audit (`HEAD` `0fca201`)

- **Repository:** `/Users/kuminhdey/Downloads/webproxy`
- **Baseline Commit:** `0fca20142d71d08170eb90a480b963a032286bbf` (`feat(proxy): support optional UPSTREAM_PROXY_URL for datacenter IP unblocking`)
- **Audit Scope:** Full read-only source inspection across Rust backend (`backend/`), React/Vite frontend (`frontend/`), container/ops definitions (`Dockerfile`, `docker-compose.yml`, `.dockerignore`, `ops/`, `scripts/`), and standalone legacy root scripts (`custom_player_server.js`, `crawler_service.py`, `crawler_service.js`).
- **Standards Applied:** `.gemini/GEMINI.md` (ECC baseline, coding standards, security checklist, delivery gates) & `/Users/kuminhdey/.gemini/ecc` (`ecc-guardrails`, `rust-patterns`, `react-patterns`, `security-review`, `performance`).

---

## 1. Executive Summary & Severity Totals

Round 1 remediation resolved key items from earlier audits (constant-time auth + hashed session keys, `spawn_blocking` offloading on DB pools, container non-root + `read_only` + `/*.py` `.dockerignore` hardening, `noUnusedLocals` / `noUnusedParameters`, HLS episode-index and `ErrorBoundary` guardrails). However, on `HEAD` `0fca201`, **22 actionable items** remain across security, performance, and ECC maintainability:

| Severity | Backend | Frontend | Infra / Scripts | Total |
|---|---:|---:|---:|---:|
| **Critical** | 1 | 0 | 0 | **1** |
| **High** | 3 | 4 | 0 | **7** |
| **Medium** | 3 | 2 | 1 | **6** |
| **Low** | 3 | 3 | 2 | **8** |
| **Total** | **10** | **9** | **3** | **22** |

Top priorities before merging optimization branches:
1. **Commit `0fca201` Dual Regression (`backend/src/proxy.rs:96-119`)**: When `UPSTREAM_PROXY_URL` is configured, `build_safe_http_client` drops `SafeDnsResolver` entirely AND routes **all** public CDN/TMDB traffic (`image.tmdb.org`, `tiktokcdn.com`, `akamaicdn.net`, `byteoversea.com`) through the slow upstream proxy via `reqwest::Proxy::all`.
2. **Dead Playlist RAM Cache & Blocking FS I/O (`backend/src/playlist_cache.rs:170, 194-217, 490-750`)**: `PlaylistCache.cache` and `get_memory`/`set_memory` exist in code, yet neither master nor segment playlist handlers call them. Every playlist read performs synchronous `.exists()` / `.metadata()` checks and disk reads.
3. **Missing HTTP Compression & Cache Headers (`backend/Cargo.toml:14`, `backend/src/lib.rs:143-223`)**: `tower-http` omits gzip/brotli compression and `Cache-Control` / `ETag` headers for immutable `/assets/*` and API metadata responses.
4. **Frontend `dompurify` High Advisories + Playback/Startup Hotspots (`frontend/package.json:14`, `frontend/index.html:24-26`, `frontend/src/api.ts:680-685`, `frontend/src/components/VideoPlayer.tsx:2298-2306, 3554-3571`)**: `npm audit --omit=dev` flags 2 High advisories in `dompurify ^3.4.17`, `getHome()` triggers a sequential anime waterfall, `VideoPlayer` re-renders ~5,095 lines 4x/sec on `onTimeUpdate`, and `MovieCard` parses `localStorage` on every card mount without `React.memo`.

---

## 2. Baseline Verification Results (`HEAD` `0fca201`)

All commands ran inline on clean `HEAD` `0fca201`:

| Check | Command | Status | Observed Result |
|---|---|---|---|
| Rust Clippy | `cargo clippy --all-targets -- -D warnings` | **PASS** | `0` warnings / errors (`23.86s` clean check; `0.70s` incremental) |
| Rust Unit Tests | `cargo test --lib -- --test-threads=1` | **FAIL** | `46 passed; 2 failed; 1 ignored` (of `49`) — live-DNS failures in `proxy::tests` |
| Rust Integration Tests | `cargo test --test api_tests -- --test-threads=1` | **FAIL** | `20 passed; 2 failed` (of `22`) — live-DNS failures in `api_tests.rs` |
| TypeScript Check | `cd frontend && npx tsc --noEmit` | **PASS** | Exit `0` (`strict`, `noUnusedLocals`, `noUnusedParameters`) |
| Frontend Unit Tests | `cd frontend && npm test` | **PASS** | `10 passed; 0 failed` (`580.34ms`, `node --test tests/*.test.mjs`) |
| Production Dependency Audit | `cd frontend && npm audit --omit=dev` | **FAIL** | `1 high` vulnerability (`dompurify <=3.4.18`: `GHSA-qm7q-q8h9-jg8q`, `GHSA-hrxw-jjj6-2g2j`) |
| Vite Production Bundle | `cd frontend && npx vite build --outDir /tmp/audit_v2_dist` | **PASS** | Built `1,630` modules in `5.35s` (details below) |
| Ops Scripts Suite | `bash scripts/test_ops_scripts.sh` | **PASS** | `9` ops tests + `7` Python `test_runtime_alert_monitor.py` tests passed (`0` failed) |

### Vite Bundle Breakdown (`HEAD` `0fca201`)
- `vendor-hls`: `594.02 kB` (`184.84 kB` gzip) — single-chunk near ECC `200 kB` gzip budget
- `vendor-react`: `223.22 kB` (`69.18 kB` gzip)
- `WatchPage`: `124.01 kB` (`32.40 kB` gzip)
- `index` (entry): `111.48 kB` (`26.72 kB` gzip)
- `AdminDashboard`: `97.88 kB` (`22.17 kB` gzip)
- `index.css`: `67.37 kB` (`11.65 kB` gzip)
- `vendor-icons`: `38.99 kB` (`8.04 kB` gzip)
- `vendor-sanitize`: `30.46 kB` (`11.69 kB` gzip)
- `MovieDetailPage`: `11.16 kB` (`3.48 kB` gzip)
- `RelatedMoviesRow`: `4.01 kB` (`1.80 kB` gzip)
- `index.html`: `5.17 kB` (`1.98 kB` gzip)

### Note on the 4 Failing Rust Tests (Root Cause Verified)
In the test environment, system DNS maps domains (`nonexistent-domain-xyz-12345.com -> 198.18.3.89`, `film4k.net -> 198.18.3.88`) into `198.18.0.0/15` (RFC 2544 benchmarking / local sinkhole range). `is_blocked_ip` (`backend/src/proxy.rs:280`) properly blocks `198.18.0.0/15`, causing:
- `proxy::tests::test_resolve_and_validate_host_fails_closed_on_dns_failure` (`backend/src/proxy.rs:1851-1855`) to receive `"Access to internal host is denied"` instead of `"Failed to resolve host via DNS"`.
- `proxy::tests::test_validate_redirect_target_rejects_ip_literals` (`backend/src/proxy.rs:1808-1810`) to fail `validate_redirect_target(&u_valid).is_ok()` for `https://film4k.net/...`.
- `test_api_proxy_stream_rejects_ip_literals_and_fails_closed_dns` (`backend/tests/api_tests.rs:1578`) and `test_api_proxy_stream_ssrf_and_valid_url` (`backend/tests/api_tests.rs:584`) to fail identically.

---

## 3. Rust Backend Audit (`@opt-backend` Action Items)

### [CRITICAL] BE-01 — Commit `0fca201`: `UPSTREAM_PROXY_URL` Drops `SafeDnsResolver` & Proxies Public CDNs
- **Location:** `backend/src/proxy.rs:96-119`
- **Observation:** When `UPSTREAM_PROXY_URL` is non-empty and valid:
  1. `builder = builder.proxy(proxy);` skips `.dns_resolver(Arc::new(SafeDnsResolver)).no_proxy()`, leaving outbound client requests without client-side DNS-rebinding private-IP checks before forwarding through the proxy.
  2. `reqwest::Proxy::all(trimmed)` routes **every** host (`image.tmdb.org`, `tiktokcdn.com`, `akamaicdn.net`, `byteoversea.com`, `ibytedtos.com`, `ibyteimg.com`) through the high-latency upstream proxy instead of routing only origin API/playlist domains (`film4k.net`, `fiml4k.fun`, or `UPSTREAM_PROXY_DOMAINS`).
  3. `build_safe_http_client` also omits `.tcp_nodelay(true)` and `.pool_max_idle_per_host(16)`.
- **Recommendation:**
  - Split outbound clients or configure host-scoped proxy routing: keep a `direct_client` (`SafeDnsResolver` + `.no_proxy()` + `.tcp_nodelay(true)` + `.pool_max_idle_per_host(16)`) for public CDNs/TMDB/segments, and route only Film4k origin fetches (`film4k.net`, `fiml4k.fun`) through the proxied client when `UPSTREAM_PROXY_URL` is set.
  - Validate `resolve_and_validate_host` cleanly when proxy-routing domains (avoiding raw unvalidated user domains) and enforce `is_valid_remote_url` + allowlist checks on all requests regardless of proxy mode.

### [HIGH] BE-02 — Missing Response Compression & Static/API Cache Headers
- **Location:** `backend/Cargo.toml:14`, `backend/src/lib.rs:143-223, 328-363`, `backend/src/proxy.rs:1654-1657`
- **Observation:**
  1. `tower-http` (`backend/Cargo.toml:14`) enables only `["cors", "fs", "trace"]`. Neither `CompressionLayer` (gzip/br) nor `SetResponseHeaderLayer` is attached in `create_app` (`lib.rs`). JSON API responses (`/api/home`, `/api/movies`, `/api/movies/:slug`), `.m3u8` playlists, and `.js`/`.css` assets are served uncompressed over the wire.
  2. `ServeDir::new(&state.frontend_dist)` emits no `Cache-Control` headers: hashed Vite bundles under `/assets/*` do not receive `public, max-age=31536000, immutable`.
  3. `spa_page_handler` (`lib.rs:328-363`) reads `index.html` from disk via `tokio::fs::read_to_string(&primary_index)` on every SPA navigation without in-memory caching or `Cache-Control: no-cache`.
  4. `/api/home`, `/api/movies`, `/api/movies/:slug` omit `Cache-Control` and `Server-Timing` headers; `/api/proxy/image` (`proxy.rs:1654-1657`) uses `public, max-age=86400, stale-while-revalidate=43200` with no `ETag` (too short for content-addressed TMDB image URLs).
- **Recommendation:** Add `compression-gzip` + `compression-br` (or `compression-full`) to `tower-http`, attach `CompressionLayer` on the router, serve `/assets/*` with `public, max-age=31536000, immutable`, cache `index.html` in memory with `Cache-Control: no-cache`, add short-TTL `Cache-Control` (`max-age=60, stale-while-revalidate=300`) + `ETag` on `/api/home` and `/api/movies/:slug`, and raise `/api/proxy/image` TTL to `604800` + `ETag`.

### [HIGH] BE-03 — Unused In-Memory Playlist Cache & Blocking FS Syscalls in Async Handlers
- **Location:** `backend/src/playlist_cache.rs:167-217, 274, 397, 490-750, 951`, `backend/src/admin.rs:1304`
- **Observation:**
  1. `PlaylistCache` defines `cache: Arc<RwLock<HashMap<String, (String, Instant)>>>` (`170`), `get_memory`/`set_memory`/`prune_memory_cache` (`194-217`), and calls `prune_memory_cache` hourly (`274`), **but `get_master_for_season_episode_server` (`490`), `get_file_for_season_episode_server` (`695`), and `crawl_and_cache_for_season_episode_server` (`951`) never call `get_memory()` or `set_memory()`**. Every single playlist hit reads `.m3u8` and `.metadata.json` from disk.
  2. `get_memory` (`194`) reads entries without enforcing TTL against `Instant` (stale entries survive up to 60 minutes until hourly prune), and neither `clear_slug_all` (`397`) nor `admin_cache_clear` (`admin.rs:1304`) clears `PlaylistCache.cache`.
  3. `master_file.exists()` (`514`), `master_file.metadata()` (`530, 599`), `file_path.exists()` (`706`), and `sub_file.exists()` (`718`) perform **synchronous blocking `std::path::Path` syscalls directly inside `async fn`** on Tokio worker threads.
  4. Concurrent requests to an uncached `(slug, season, ep, server)` trigger duplicate upstream crawls (no singleflight / in-flight `OnceCell` or `Notify` coalescing), and `crawl_and_cache_*` does not immediately warm `v0.m3u8` / `a0.m3u8` into RAM after saving.
- **Recommendation:** Wire `get_memory`/`set_memory` (with TTL enforcement, byte-bounded eviction, and invalidation in `clear_slug_all` / `admin_cache_clear`), convert `.exists()`/`.metadata()` to `tokio::fs::try_exists` / `tokio::fs::metadata`, add per-key singleflight coalescing on upstream playlist crawls, and warm `v0.m3u8`/`a0.m3u8` into RAM on master fetch.

### [HIGH] BE-04 — SQLite Pragmas, Missing Query Indexes, N+1 Queries & Admin Sync Dir Scans
- **Location:** `backend/src/db.rs:154-173, 221-426, 1895-1915, 2041-2052`, `backend/src/admin.rs:533-534, 609`, `backend/src/crawler.rs`
- **Observation:**
  1. `Database::new` (`db.rs:154-171`) and `run_migrations` (`221-224`) omit performance pragmas (`PRAGMA cache_size = -16000;`, `PRAGMA temp_store = MEMORY;`, `PRAGMA mmap_size = 134217728;`) on writer and reader connections.
  2. Schema migrations v1-v5 (`241-426`) only create `idx_movies_type`, `idx_episodes_movie`, and `idx_playlist_cache_expires`. Catalog sorting/filtering queries scan without composite indexes on `(movie_type, year DESC, score DESC)`, `updated_at DESC`, or `episodes(movie_slug, season, episode)`.
  3. `get_stats()` (`1895-1915`) issues 3 separate `COUNT(*)` table scans across `movies` instead of 1 conditional aggregation; `generate_fallback_home()` (`2041-2052`) issues 5 sequential `get_movies` calls (10 total queries); `CrawlerService::parse_home_section` calls `upsert_movie_with_fence` item-by-item rather than batching in a transaction.
  4. `admin_stats` (`admin.rs:533-534`) performs synchronous recursive `dir_size` + `count_cached_playlists`, and `admin_movies` (`admin.rs:609`) scans the entire playlist cache directory via `cached_slugs_set(&base_dir)` on every filtered/paginated request.
- **Recommendation:** Add a v6 migration for composite `movies` and `episodes` indexes, apply SQLite memory pragmas on file reader/writer pools, collapse `get_stats()` into 1 query, parallelize or combine `generate_fallback_home()`, cache `admin_stats` FS metrics briefly (or query DB `playlist_cache` table), and batch crawler upserts.

### [MEDIUM] BE-05 — Permissive Default CORS Allows Any `https://*` Origin With Credentials
- **Location:** `backend/src/lib.rs:155-159`
- **Observation:** When `ALLOWED_FRONTEND_ORIGINS` is unset, `CorsLayer` allows **any** origin starting with `https://` (`s.starts_with("https://")`) while enabling `allow_credentials(true)`. Any third-party HTTPS site can issue credentialed cross-origin requests if the admin cookie uses `SameSite=None` or permissive browser contexts.
- **Recommendation:** Restrict the default origin predicate to explicit `ALLOWED_FRONTEND_ORIGINS` / configured `SITE_URL` + localhost development origins, failing closed for arbitrary `https://*` sites.

### [MEDIUM] BE-06 — Silent `unwrap_or_default()` Error Masking in Read Endpoints
- **Location:** `backend/src/lib.rs:434, 475, 506, 514`
- **Observation:** `get_home`, `list_movies`, `get_movie`, and search/recommendation handlers swallow `spawn_blocking` join/DB errors with `.unwrap_or_default()`, returning HTTP `200 OK` with empty lists instead of logging errors and returning `503 Service Unavailable` / `500`.
- **Recommendation:** Propagate `JoinError` / DB failures via a structured error response with contextual `tracing::error!` logs.

### [MEDIUM] BE-07 — `check_health` Hardcoded Migration Count, Raw Upstream Errors & Test DNS Coupling
- **Location:** `backend/src/db.rs:493-509`, `backend/src/proxy.rs:1430-1453, 1808, 1852`, `backend/src/admin.rs:25, 295, 413`, `backend/tests/api_tests.rs:584, 1578`
- **Observation:**
  1. `db.rs:493-509`: `check_health` hardcodes `version IN (1, 2, 3, 4, 5)` and `count == 5` (adding a v6 index migration will break readiness unless updated alongside).
  2. `proxy.rs:1430-1434, 1449-1453`: non-200 playlist error responses forward raw upstream `body_text` to clients rather than bounded redacted diagnostics.
  3. `admin.rs:25, 295, 413`: `admin_login` still returns raw `token` in the JSON body alongside the `HttpOnly` cookie, and `MAX_ACTIVE_SESSIONS = 64` evicts active sessions silently.
  4. `proxy.rs:1808, 1852` & `api_tests.rs:584, 1578`: live external DNS calls cause 4 tests to fail in offline/fake-IP environments (`198.18.0.0/15`).
- **Recommendation:** Update `check_health` to match `LATEST_SCHEMA_VERSION`, bound/sanitize upstream error responses in `handle_stream_proxy`, and decouple unit/integration DNS tests via an injectable resolver or local test DNS stub.

### [LOW] BE-08 — Missing Request Body Limit on Non-Admin Routes & Global Connection Pool Tuning
- **Location:** `backend/src/lib.rs:143-223`, `backend/src/proxy.rs:96-119`
- **Observation:** Router does not apply an explicit `DefaultBodyLimit` layer across JSON endpoints (though POST endpoints are currently admin-scoped), and `build_safe_http_client` creates default pool settings without `pool_max_idle_per_host` or HTTP/2 adaptive window tuning.
- **Recommendation:** Add an explicit `DefaultBodyLimit` (`64 KiB` / `256 KiB` for admin JSON) and configure `pool_max_idle_per_host(16)` + `tcp_nodelay(true)`.

### [LOW] BE-09 — Startup Seeding Synchronous Cost Before Binding Readiness
- **Location:** `backend/src/main.rs:20-60`
- **Observation:** Server startup synchronously reads and seeds `film4k_master_database.json` on startup if empty; on large seed files, deferring non-critical enrichment or running inside `spawn_blocking` cleanly preserves fast readiness transitions.

### [LOW] BE-10 — Unbounded `movie_slug` / Tag Filtering Without `LIMIT` Guardrails on Legacy Helper Paths
- **Location:** `backend/src/models.rs`, `backend/src/db.rs`
- **Observation:** Ensure all search/suggest/category queries enforce upper-bound `LIMIT` (`<= 100`) uniformly at the DB layer rather than relying solely on handler defaults.

---

## 4. React / Vite Frontend Audit (`@opt-frontend` Action Items)

### [HIGH] FE-01 — Vulnerable `dompurify ^3.4.17` Dependency (2 High Advisories)
- **Location:** `frontend/package.json:14`, `npm audit --omit=dev`
- **Observation:** `npm audit --omit=dev` reports `dompurify <=3.4.18` affected by **High** advisories `GHSA-qm7q-q8h9-jg8q` and `GHSA-hrxw-jjj6-2g2j` (`SAFE_FOR_TEMPLATES` template-reassembly issue with nested `<form>` and orphaned end tags).
- **Recommendation:** Upgrade `dompurify` in `frontend/package.json` to patched `>=3.4.19` (via `npm install dompurify@latest`), verify `package-lock.json`, and re-run `npm audit --omit=dev`.

### [HIGH] FE-02 — Startup Waterfalls: Render-Blocking Google Font, Sequential `getHome()` & Preload Gaps
- **Location:** `frontend/index.html:24-26`, `frontend/src/api.ts:680-685`, `frontend/src/App.tsx:29-37`
- **Observation:**
  1. `frontend/index.html:24-26` loads Google Fonts synchronously (`<link href="https://fonts.googleapis.com/css2?family=Plus+Jakarta+Sans:wght@400;600;700;800&display=swap" rel="stylesheet" />`), blocking FCP on cross-origin font CSS and omitting weight `500`. It also lacks `<link rel="preload" href="/api/home" as="fetch" crossorigin>` to start the home API fetch before JS bundle evaluation completes.
  2. `frontend/src/api.ts:680-685`: `getHome()` awaits `/api/home`, and **sequentially** awaits `getMovies({ category: 'hoat-hinh', limit: 12 })` when `anime` items are missing, stalling initial Home paint instead of letting `/api/home` return populated `anime` or fetching fallback non-blockingly. `getHome()` also lacks in-flight request deduplication.
  3. `frontend/src/App.tsx:29-37`: Lazy routes (`MovieDetailPage`, `WatchPage`) create a serial waterfall on movie click / play (download route chunk -> mount -> fetch `/api/movies/:slug` -> download `vendor-hls` `594.02 kB` -> parse `master.m3u8`).
- **Recommendation:** Switch Google Fonts link to non-blocking load (`media="print" onload="this.media='all'"` + `<noscript>` fallback, add `500` weight), add `<link rel="preload" href="/api/home" as="fetch" crossorigin>`, deduplicate `getHome()` + remove the serial anime waterfall, and prefetch `MovieDetailPage`/`WatchPage` + `/api/movies/:slug` (and `master.m3u8` on watch CTA hover/mount).

### [HIGH] FE-03 — `VideoPlayer.tsx` 4x/sec Full Re-Renders & Unoptimized HLS Startup Config
- **Location:** `frontend/src/components/VideoPlayer.tsx:2298-2306, 3554-3571`
- **Observation:**
  1. `VideoPlayer.tsx` is a 5,095-line monolith with ~35 `useState` hooks. `onTimeUpdate` (`3554-3571`) triggers `setCurrentTime(cur)` + `syncBufferMetrics()` ~4 times per second, re-rendering the entire component tree (settings definitions, keyboard shortcuts modal definition, SVG icons, episode drawer DOM, `activeColorPreset`, etc.) on every time tick.
  2. `new Hls(...)` (`2298-2306`) sets `maxBufferLength: 60`, `maxMaxBufferLength: 120`, `backBufferLength: 90` and omits `startFragPrefetch: true`, `capLevelToPlayerSize: true`, `manifestLoadingTimeOut`, `fragLoadingTimeOut`, and `abrEwmaDefaultEstimate`. There is no next-episode `master.m3u8` prefetch when playback passes 75%.
  3. Static `import Hls from 'hls.js'` forces `vendor-hls` (`594.02 kB` / `184.84 kB` gzip) to load whenever `WatchPage` loads, even on Safari native HLS or before player mount.
- **Recommendation:** Isolate playback progress (`currentTime`, `buffered`, buffer health) into a dedicated `<PlayerProgressBar />` / `<StatsOverlay />` driven by refs or narrow subscriptions; tune `Hls` config (`startFragPrefetch: true`, `capLevelToPlayerSize: true`, conservative `maxBufferLength: 30` for faster TTFF, explicit timeouts); dynamically `import('hls.js')` when `Hls.isSupported()` is needed; prefetch next episode `master.m3u8` past 75% playback.

### [HIGH] FE-04 — Oversized Image URLs, Portrait Hero Mismatch & `MovieCard` Memo/`localStorage` Churn
- **Location:** `frontend/src/utils.ts:195-257`, `frontend/src/components/HeroBanner.tsx:77`, `frontend/src/components/MovieCard.tsx:12-29`
- **Observation:**
  1. `getImageUrl` (`utils.ts:195-257`) forwards full-resolution TMDB `original` / `w1280` paths unchanged to `200px`-wide `MovieCard` thumbnails, `48x64` `LiveSearch` items, `320x180` `ContinueWatchingRow` cards, and `64x96` `WatchPage` thumbnails.
  2. `HeroBanner.tsx:77` renders `current.poster_url || current.thumb_url` inside a widescreen 16:9 hero banner, prioritizing portrait poster imagery over landscape `backdrop` / `thumb_url`.
  3. `MovieCard.tsx:12-29` is **not wrapped in `React.memo`**, registers two global `window.addEventListener` listeners (`bofilm_favorites_update`, `storage`) per card instance, and calls `isFavorite(movie.slug)` (`JSON.parse(localStorage.getItem('bofilm_favorites'))`) across every rendered card (36–60 `JSON.parse` calls on Home alone).
- **Recommendation:** Support optional target width in `getImageUrl(url, width)` rewriting `/t/p/original/` -> `/t/p/w342/` (cards), `w500/` (details), `w780`/`w1280` (hero); prefer landscape `thumb_url` / backdrop on `HeroBanner.tsx:77`; maintain a single shared reactive favorites `Set<string>` (module subscription or context) and wrap `MovieCard` in `React.memo`.

### [MEDIUM] FE-05 — Service Worker Immutable Asset Strategy & One-Shot Cache-Heal Latch
- **Location:** `frontend/public/sw.js:1, 102-119`, `frontend/index.html:27-77`
- **Observation:**
  1. `sw.js:102-119` serves hashed `/assets/*` bundles with stale-while-revalidate rather than cache-first, triggering redundant background re-fetches of content-hashed files.
  2. `index.html:27-77` sets `sessionStorage.setItem('bofilm_cache_healed', '1')` on recovery and never resets the flag after clean boot, preventing recovery from firing again if a subsequent asset error occurs in the same tab session.
- **Recommendation:** Use cache-first for `/assets/*` (bump `CACHE_NAME`) and clear `bofilm_cache_healed` once React mounts cleanly.

### [MEDIUM] FE-06 — `AdminDashboard` Dual Login Probe, Legacy `sessionStorage` Token & Modal Closures
- **Location:** `frontend/src/components/AdminDashboard.tsx:63-71, 693-759, 850, 1005, 1059, 1160`, `frontend/src/components/admin/AdminMovieFormModal.tsx:118`
- **Observation:**
  1. `AdminDashboard.tsx:63-71` keeps legacy `sessionStorage.getItem('bofilm_admin_token')` fallback even though `HttpOnly` cookie auth is primary.
  2. `AdminDashboard.tsx:693-759` performs `POST /api/admin/login`, then executes a redundant `GET /api/admin/stats` (`cookieProbe`), and `useEffect` immediately fires `fetchStats` again upon `setIsAuthenticated(true)`.
  3. Confirm modal triggers (`requestFullCrawlConfirm` `850`, `requestClearAllCacheConfirm` `1005`, `requestClearMovieCacheConfirm` `1059`, `requestDeleteMovieConfirm` `1160`) pass inline handlers that should lock/deduplicate in-flight mutations (`isExecutingAction`) and avoid stale closure captures.
- **Recommendation:** Drop `sessionStorage` bearer persistence when cookie auth is active, eliminate the duplicate post-login `/api/admin/stats` call, and guard confirm modal execution with in-flight disable state.

### [LOW] FE-07 — Duplicate Episode Parsing Logic Across `WatchPage` & `VideoPlayer`
- **Location:** `frontend/src/components/WatchPage.tsx:17-53`, `frontend/src/components/VideoPlayer.tsx:381-417, 570-578`
- **Observation:** `parseEpisodeNumber` (`WatchPage.tsx`) and `parseEpisodeNum` (`VideoPlayer.tsx`) duplicate episode number extraction logic; extract into `frontend/src/utils/episode.ts`.

### [LOW] FE-08 — Inline `<style>` Injection Inside `VideoPlayer` JSX
- **Location:** `frontend/src/components/VideoPlayer.tsx:3128-3145, 3282-3287, 4038-4041`
- **Observation:** `VideoPlayer` injects `<style>` blocks directly during render instead of defining static styles in `frontend/src/index.css`.

### [LOW] FE-09 — `vite.config.ts` `manualChunks` Substring Check & Missing Route Prefetching
- **Location:** `frontend/vite.config.ts:29-35`, `frontend/src/components/MovieCard.tsx`
- **Observation:** `vendor-hls` (`184.84 kB` gzip) + `WatchPage` (`32.40 kB` gzip) exceed `200 kB` gzip when combined. Adding hover/focus chunk preloading on `MovieCard` and lazy `hls.js` import keeps initial navigation responsive.

---

## 5. Infra, Container, Ops & Standalone Root Scripts Audit

### [GOOD] Container & Ops Posture (`Dockerfile`, `docker-compose.yml`, `.dockerignore`, `ops/`, `scripts/`)
- `Dockerfile:1-89` builds a multi-stage Rust release binary (`opt-level=3`, `lto=true`, `codegen-units=1`, `panic="abort"`, `strip=true` in `Cargo.toml:6-11`), runs as non-root `appuser` (`10001:10001`), copies `scripts/backup_sqlite.sh` + `restore_rehearsal.sh`, and enforces `HEALTHCHECK` against `/health/ready`.
- `docker-compose.yml:1-40` locks down runtime (`read_only: true`, `cap_drop: ALL`, `no-new-privileges:true`, `pids_limit: 256`, `mem_limit: 1g`, writable `tmpfs: /tmp`).
- `.dockerignore:1-37` excludes root `/*.py`, `*.js`, `movies.db*`, `playlists_cache`, `node_modules`, and `target`.
- `ops/systemd/webproxy-runtime-alerts.{service,timer}` and `scripts/{backup_sqlite.sh,restore_rehearsal.sh,install_runtime_alerts.sh,runtime_alert_monitor.py,send_ci_failure_alert.sh}` pass all 9 ops assertions + 7 unit tests (`bash scripts/test_ops_scripts.sh`).

### [MEDIUM] INF-01 — `custom_player_server.js` Fails Open When `PLAYER_SERVER_TOKEN` Is Unset & Defines Unused `STREAM_HMAC_SECRET`
- **Location:** `custom_player_server.js:13-14, 430-433, 565-670`
- **Observation:**
  1. `isAuthorizedResolveRequest` (`430-433`) returns `true` when `PLAYER_SERVER_TOKEN` is empty, opening Puppeteer browser resolution (`POST /api/resolve`) without authentication if bound to a non-loopback host (`HOST` env).
  2. `STREAM_HMAC_SECRET` (`line 14`) is generated on startup but never verified on `GET /stream.m3u8` (`565-578`) or `GET /segment` (`580-668`).
- **Recommendation:** Require `PLAYER_SERVER_TOKEN` (fail closed or generate an ephemeral startup secret on non-loopback bind) and enforce HMAC token validation on `/stream.m3u8` and `/segment` if `custom_player_server.js` remains supported.

### [LOW] INF-02 — Legacy Crawler Scripts Hardcode Legacy Domain & Unauthenticated Trigger Fallback
- **Location:** `crawler_service.py:132, 159`, `crawler_service.js:179, 327, 351`
- **Observation:** Both scripts construct `proxyStreamUrl` using `https://secret.dangducminh.io.vn/?url=...`, and `crawler_service.js:179` falls back to `/api/crawler/trigger` when `ADMIN_TOKEN` is empty.

### [LOW] INF-03 — Root Directory Clutter (~30 Ad-Hoc Debug/Benchmark Scripts)
- **Location:** Repository root (`benchmark_speed_comparison.py`, `benchmark_windows.py`, `test_*.js`, `*_bundle.js`, `vps_main*.py`, `shaka_*.js`, `usedata.js`)
- **Observation:** ~30 one-off scripts sit at repository root alongside active production files. While `.dockerignore` prevents container inclusion, archiving or deleting obsolete debug files reduces repo noise and scanner surface.
