# BÁO CÁO TỔNG HỢP VÒNG 2 — KIỂM TOÁN MÃ NGUỒN ECC, TỐI ƯU TỐC ĐỘ TẢI TRANG & VIDEO, VÀ KIỂM CHỨNG HÀNH VI UI/UX PLAYWRIGHT

- **Dự án:** Bơ Film — Avocado Cinema (`webproxy` — Rust/Axum Backend + React/Vite Frontend)
- **Kho mã nguồn:** `/Users/kuminhdey/Downloads/webproxy`
- **Baseline (Trước tối ưu / Phase A):** `0fca201` (`main`)
- **Bản tích hợp cuối (Sau tối ưu / Phase B):** `6da5c03` (`main`, **chỉ lưu cục bộ — chưa `git push` lên `origin`**)
- **Các nhánh tối ưu đã hợp nhất sạch:**
  - `perf/backend-video-speed` (`710a535` -> merge `91dcdb7`)
  - `perf/frontend-load-video-speed` (`151d246`, `0e151a2`, `b882e82` -> merge `856b3fc`, `6da5c03`)
- **Trạng thái cuối cùng:** **ĐẠT CHUẨN PHÁT HÀNH (100% GREEN — 0 lỗi trang, 0 hồi quy, 100% test xanh, 0 biến đổi DB gốc)**
- **Báo cáo thành phần liên quan:**
  - Kiểm toán ECC mã nguồn Vòng 2: [audit_v2_ecc_source.md](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_v2_ecc_source.md)
  - Kiểm thử hành vi & tốc độ Web + Video Player (Phase A & B): [audit_v2_uiux_web_player.md](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_v2_uiux_web_player.md)
  - Kiểm thử hành vi & tốc độ Admin Panel (Phase A & B): [audit_v2_uiux_admin.md](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_v2_uiux_admin.md)

---

## 1. Tóm Tắt Điều Hành (Executive Summary)

Đợt Kiểm toán & Tối ưu Vòng 2 được triển khai theo quy trình hai pha khép kín (**Phase A Baseline -> Tối ưu Backend/Frontend + Sửa toàn bộ lỗi ECC/UX -> Tích hợp & Build kiểm thử -> Phase B Tái kiểm chứng Playwright thực tế trên binary `release` + `frontend/dist`**):

1. **Tăng tốc rõ rệt Tốc Độ Tải Trang (Page Load) & Băng Thông:**
   - Bật nén **Brotli (`br`) / Gzip** ở tầng `tower-http`, áp dụng `Cache-Control` phân tầng (`immutable` 1 năm cho `/assets/*`, `no-cache` cho SPA shell/`sw.js`, `no-store, private` cho toàn bộ `/api/admin/*`), weak `ETag` + `304 Not Modified`, sửa lỗi **Service Worker tự reload đúp khi truy cập lần đầu** (`ADM-02`/`WEB-02`: `1 -> 0` trên 9/9 lượt tải lạnh), gỡ waterfall `getHome()` & font chặn hiển thị, tối ưu kích thước ảnh TMDB theo slot hiển thị, và tách tải động `hls.js` (`592.63 kB` raw).
   - **Desktop Home (`/`):** Tổng dữ liệu truyền giảm **`-73.3%`** (`1,884.4 KiB -> 502.2 KiB`), JS giảm **`-69.8%`**, CSS giảm **`-79.5%`**, API `/api/home` giảm **`-91.6%`** (`40.4 KiB -> 3.4 KiB`).
   - **Desktop Watch (`/xem-phim/...`):** Tổng dữ liệu giảm **`-57.3%`**, JS giảm **`-67.1%`** (`1,102.2 -> 362.1 KiB`), TTFB giảm **`-92.0%`** (`25 ms -> 2 ms`), FCP giảm **`-70.3%`** (`364 ms -> 108 ms`), và **CLS giảm `-99.7%`** (`0.3983 -> 0.0011`, khắc phục triệt để lỗi vượt ngưỡng `0.25`).
   - **Admin Panel (`/admin` Cold Load):** Tổng băng thông truyền giảm **`-87.4%`** (`1,206.3 KB -> 152.3 KB`), JS truyền giảm **`-86.8%`**, CSS truyền giảm **`-92.3%`**, warm reload tiêu thụ **`0 B`** dây mạng cho JS/CSS nhờ SW cache-first (`bofilm-shell-v6`).

2. **Tăng tốc Khởi Phát Video (TTFF) & Độ Tin Cậy Phát HLS:**
   - Kích hoạt bộ nhớ đệm **Playlist RAM LRU+TTL có giới hạn (`512` mục / `32 MiB`)** với `AtomicU64` không khóa ghi trên luồng đọc, chuyển toàn bộ kiểm tra tệp sang bất đồng bộ `tokio::fs`, ghép yêu cầu trùng lặp (singleflight), và **nạp trước song song (`SUB_PLAYLIST_CONCURRENCY=6`)** sub-playlist video (`v*.m3u8`), âm thanh (`a*.m3u8`) và phụ đề (`s*.m3u8`) ngay khi tải `master.m3u8`, kèm header đo lường `Server-Timing`.
   - **Video TTFF (Lần đầu / `disk_hit`):** Giảm **`-31.7%`** (`2,046 ms -> 1,397 ms`); độ trễ `master.m3u8` giảm **`-83.1%`** (`59 ms -> 10 ms`).
   - **Video TTFF (Cache ấm / `ram_hit`):** `readyState >= 2` giảm **`-74.0%`** (`2,865 ms -> 746 ms`), khung hình đầu tiên (`currentTime > 0`) giảm **`-68.6%`** (`2,865 ms -> 899 ms`), `Server-Timing` đạt **`0.99 ms`** cho `master.m3u8` và **`0.00 ms`** cho `v1.m3u8` đã nạp trước vào RAM.
   - **Phát hiện và sửa kịp thời 1 lỗi hồi quy nghiêm trọng ngay trong Phase B (`#53` -> `b882e82` -> `6da5c03`):** Trong lần chạy Phase B đầu tiên, Playwright phát hiện trang Watch lạnh bị treo ở `00:00 / 00:00` khi prefetch manifest sớm từ `index.html` hoàn tất trước `hls.loadSource()`, khiến `pLoader` gọi `onSuccess` đồng bộ trước khi `hls.attachMedia(video)` và sự kiện `MANIFEST_PARSED` kịp đăng ký. Lỗi đã được sửa dứt điểm (`setTimeout(..., 0)` + gán `this.context`/`this.stats` trong `hlsLoader.ts`, đảo thứ tự đăng ký listener + `attachMedia` trước `loadSource` trong `VideoPlayer.tsx`, bổ sung 2 unit test hồi quy mới trong `hlsPrefetchOrdering.test.mjs`) và tái kiểm chứng 100% xanh.

3. **Khắc Phục Toàn Bộ Lỗi Bảo Mật ECC & Hành Vi UI/UX:**
   - Sửa lỗi nghiêm trọng commit `0fca201` (`BE-01`): tách đường truyền `UPSTREAM_PROXY_URL` chỉ áp dụng cho máy chủ gốc `film4k.net`/`fiml4k.fun`, giữ nguyên `SafeDnsResolver` + kết nối trực tiếp pooling cho TMDB và các CDN phát video.
   - Nâng cấp `dompurify` lên `^3.5.1` (`FE-01`): **`0` lỗ hổng** khi chạy `npm audit --omit=dev`.
   - Đóng **12/12** lỗi Web/Player (`WEB-01..WEB-12`) và **7/7** lỗi Admin (`ADM-01..ADM-07`), nâng điểm tổng hợp **Taste Skill 2.5 + UI/UX Pro Max**:
     - **Public Web & Video Player:** **`7.3 / 10 -> 9.6 / 10` (`+2.3`)**
     - **Admin Panel (`/admin`):** **`8.6 / 10 -> 9.9 / 10` (`+1.3`)**

---

## 2. Bảng So Sánh Tốc Độ Trước / Sau (Before vs After Speed Benchmarks)

### 2.1. Tốc Độ Tải Trang Công Khai — Public Storefront & Watch (Cold Browser Context)

Đo thực tế trên Headless Chrome (Playwright) ở cả 3 kích thước màn hình; Phase A chạy trên `0fca201`, Phase B chạy trên `6da5c03` với binary release `target/release/webproxy_backend` (`7.6 MB`):

| Thiết bị / Viewport | Tuyến (Route) | Tổng Truyền (Before -> After) | JS Truyền (Before -> After) | CSS Truyền (Before -> After) | TTFB (Before -> After) | FCP (Before -> After) | CLS (Before -> After) | SW Reload | Nén & `Server-Timing` |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| **Desktop `1440x900`** | `/` (Trang chủ) | `1,884.4` -> **`502.2 KiB` (`-73.3%`)** | `365.9` -> **`110.4 KiB` (`-69.8%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `3 ms` -> `20 ms`* | `—` -> **`140 ms`** | `0.0003` -> **`0.0003`** | `1` -> **`0`** | `br`, `immutable`, `2.07 ms` |
| **Desktop `1440x900`** | `/phim/spider-man-brand-new-day` | `890.8` -> **`661.8 KiB` (`-25.7%`)** | `411.5` -> **`132.1 KiB` (`-67.9%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `10 ms` -> **`4 ms` (`-60%`)** | `344 ms` -> **`128 ms` (`-62.8%`)** | `0.0077` -> **`0.0000`** | `1` -> **`0`** | `br`, `immutable`, `1.67 ms` |
| **Desktop `1440x900`** | `/xem-phim/spider-man-brand-new-day/full` | `1,302.3` -> **`556.5 KiB` (`-57.3%`)** | `1,102.2` -> **`362.1 KiB` (`-67.1%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `25 ms` -> **`2 ms` (`-92.0%`)** | `364 ms` -> **`108 ms` (`-70.3%`)** | `0.3983` -> **`0.0011` (`-99.7%`)** | `1` -> **`0`** | `br`, `immutable`, `0.72 ms` |
| **Tablet `768x1024`** | `/` (Trang chủ) | `631.5` -> **`316.4 KiB` (`-49.9%`)** | `365.9` -> **`110.4 KiB` (`-69.8%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `5 ms` -> **`1 ms` (`-80%`)** | `128 ms` -> **`96 ms` (`-25.0%`)** | `0.0005` -> **`0.0009`** | `1` -> **`0`** | `br`, `immutable`, `0.96 ms` |
| **Tablet `768x1024`** | `/phim/spider-man-brand-new-day` | `1,148.9` -> **`436.7 KiB` (`-62.0%`)** | `411.5` -> **`132.1 KiB` (`-67.9%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `31 ms` -> **`3 ms` (`-90.3%`)** | `104 ms` -> **`80 ms` (`-23.1%`)** | `0.0748` -> **`0.0007` (`-99.1%`)** | `1` -> **`0`** | `br`, `immutable`, `0.38 ms` |
| **Tablet `768x1024`** | `/xem-phim/spider-man-brand-new-day/full` | `1,495.4` -> **`411.4 KiB` (`-72.5%`)** | `1,102.2` -> **`362.1 KiB` (`-67.1%`)** | `67.2` -> **`13.9 KiB` (`-79.3%`)** | `9 ms` -> **`1 ms` (`-88.9%`)** | `400 ms` -> **`72 ms` (`-82.0%`)** | `0.1940` -> **`0.0020` (`-99.0%`)** | `1` -> **`0`** | `br`, `immutable`, `0.74 ms` |
| **Mobile `390x844`** | `/` (Trang chủ) | `847.2` -> **`359.7 KiB` (`-57.5%`)** | `365.9` -> **`110.4 KiB` (`-69.8%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `8 ms` -> **`1 ms` (`-87.5%`)** | `84 ms` -> **`64 ms` (`-23.8%`)** | `0.0000` -> **`0.0002`** | `1` -> **`0`** | `br`, `immutable`, `0.43 ms` |
| **Mobile `390x844`** | `/phim/spider-man-brand-new-day` | `611.7` -> **`384.7 KiB` (`-37.1%`)** | `411.5` -> **`132.1 KiB` (`-67.9%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `9 ms` -> **`2 ms` (`-77.8%`)** | `200 ms` -> **`44 ms` (`-78.0%`)** | `0.1076` -> **`0.0000` (`-100%`)** | `1` -> **`0`** | `br`, `immutable`, `0.18 ms` |
| **Mobile `390x844`** | `/xem-phim/spider-man-brand-new-day/full` | `1,246.2` -> **`598.8 KiB` (`-51.9%`)** | `1,102.2` -> **`362.1 KiB` (`-67.1%`)** | `67.2` -> **`13.8 KiB` (`-79.5%`)** | `17 ms` -> **`1 ms` (`-94.1%`)** | `136 ms` -> **`44 ms` (`-67.6%`)** | `0.3156` -> **`0.1352` (`-57.2%`)** | `1` -> **`0`** | `br`, `immutable`, `0.31 ms` |

> \* Yêu cầu đầu tiên ngay sau khi khởi chạy tiến trình server làm nóng cache RAM `index.html` và bộ nén Brotli (`20 ms`); toàn bộ các yêu cầu kế tiếp đạt **`1–4 ms` TTFB**. API `/api/home` giảm **`-91.6%`** (`40.4 KiB -> 3.4 KiB`).

### 2.2. Tốc Độ Tải Trang Quản Trị — Admin Panel (`/admin`, Desktop `1440x900`)

| Kịch bản đo (`/admin`) | Chỉ số | Phase A Baseline (`0fca201`) | Phase B After (`856b3fc` / `6da5c03`) | Thay đổi |
|---|---|---:|---:|---|
| **Cold Load (Trình duyệt mới)** | Navigation / SW Reload | `2` (reload đúp) | **`1`** (`swReloadDetected: false`) | **Loại bỏ 100% reload đúp** |
| **Cold Load** | Tổng Encoded Transfer | `1,206,304 B` (`1.15 MiB`) | **`152,267 B` (`148.7 KiB`, `br`)** | **`-87.4%`** |
| **Cold Load** | JS Encoded (`4` chunks) | `943,134 B` (`8` req) | **`124,566 B` (`4` req, `br`)** | **`-86.8%`** |
| **Cold Load** | CSS Encoded | `148,268 B` | **`11,481 B` (`br`)** | **`-92.3%`** |
| **Cold Load** | TTFB / CLS | `1.7 ms` / `0.0002` | **`1.2 ms` / `0.0001`** | **`-29.4%` TTFB / `-50%` CLS** |
| **Warm Reload (Đã đăng nhập)** | DCL / Load Event | `73.3 ms` / `73.6 ms` | **`52.4 ms` / `52.6 ms`** | **`-28.5%`** |
| **Warm Reload** | FCP | `68 ms` | **`56 ms`** | **`-17.6%`** |
| **Warm Reload** | JS / CSS Wire Transfer | `471,567 B` / `74,134 B` | **`0 B` / `0 B`** (SW cache-first) | **`-100%` wire bytes** |
| **API Quản Trị** | `/api/admin/stats`, `/movies` | Chưa nén, không cache header | `1.3–12.3 ms`, `br`, **`no-store, private`** | Nhanh & bảo mật cache tuyệt đối |

### 2.3. Tốc Độ Khởi Phát Video (TTFF) & Tỷ Lệ Nén Playlist HLS

| Kịch bản đo Video / Playlist | Phase A Baseline (`0fca201`) | Phase B After (`6da5c03`) | Cải thiện | Ghi chú `Server-Timing` & Nén |
|---|---:|---:|---:|---|
| **Playlist First Hit (`disk_hit`) — `readyState >= 2`** | `2,046 ms` | **`1,397 ms`** | **`-31.7%`** | `master.m3u8`: `10 ms` (`-83.1%` vs `59 ms`), `disk_hit 15.55 ms`, `v1.m3u8`: `0.78 ms` (`br`) |
| **Playlist First Hit (`disk_hit`) — First Frame (`currentTime > 0`)** | `2,046 ms` | **`1,397 ms`** | **`-31.7%`** | `readyState: 4`, `0` SW reload, phát mượt `1280x720` H.264/AAC |
| **Playlist Warm Hit (`ram_hit`) — `readyState >= 2`** | `2,865 ms` | **`746 ms`** | **`-74.0%`** | `master.m3u8`: `ram_hit;dur=0.99` (`br`), `v1.m3u8`: **`ram_hit;dur=0.00`** (pre-warmed!), `0` SW reload |
| **Playlist Warm Hit (`ram_hit`) — First Frame (`currentTime > 0`)** | `2,865 ms` | **`899 ms`** | **`-68.6%`** | Không có RTT lặp lại nhờ handoff bất đồng bộ `pLoader` |
| **Micro-benchmark Backend `/api/home` (JSON)** | `19,671 B` raw | **`2,291 B` (`br`) / `2,397 B` (`gzip`)** | **`-88.4%` (`br`)** | `Server-Timing: cache;desc="db_fallback";dur=0.90` |
| **Micro-benchmark Backend `v0.m3u8` (Pre-warmed RAM)** | `16,250 B` raw | **`458 B` (`br`) / `836 B` (`gzip`)** | **`-97.2%` (`br`)** | `Server-Timing: cache;desc="ram_hit";dur=0.01` (`~80x` nhanh hơn đọc đĩa) |
| **Real Upstream (`spider-man-brand-new-day`, `light-to-the-night` Ep 2)** | `403` (host `198.18.0.0/15` TUN DNS) | `403` (host `198.18.0.0/15` TUN DNS) | An toàn & Failover chuẩn | `SafeDnsResolver` chặn đúng dải sinkhole `198.18.3.87`; tự động failover Server 1 -> 2 -> 3 & xác nhận failover `403` -> `?server=1` đạt `readyState: 4` |

---

## 3. Tổng Hợp Kiểm Toán Mã Nguồn ECC Vòng 2 & Các Bản Sửa Lỗi Đã Tích Hợp

Kiểm toán nguồn Vòng 2 (`audit-ecc`, xem [audit_v2_ecc_source.md](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_v2_ecc_source.md)) phát hiện **22 hạng mục** (`1` Critical, `7` High, `6` Medium, `8` Low), kết hợp cùng **12 hạng mục** từ kiểm thử Web/Player (`WEB-01..WEB-12`) và **7 hạng mục** từ Admin (`ADM-01..ADM-07`). Toàn bộ các lỗi Backend & Frontend mức Critical/High/Medium/Low đều đã được khắc phục và tích hợp trên `main` (`6da5c03`):

### 3.1. Hạng Mục Backend & Bảo Mật (`perf/backend-video-speed` -> `710a535` -> `91dcdb7`)

| Mã | Mức độ | Vị trí (`file:line`) | Vấn đề phát hiện | Bản sửa đã tích hợp & kiểm chứng |
|---|---|---|---|---|
| **BE-01** | **CRITICAL** | [backend/src/proxy.rs:96-176](file:///Users/kuminhdey/Downloads/webproxy/backend/src/proxy.rs#L96-L176), [docker-compose.yml](file:///Users/kuminhdey/Downloads/webproxy/docker-compose.yml) | Commit `0fca201` bỏ `SafeDnsResolver` khi bật `UPSTREAM_PROXY_URL` và đẩy toàn bộ TMDB/CDN qua proxy chậm bằng `Proxy::all`. | Tách `build_direct_safe_http_client` (`SafeDnsResolver`, `.no_proxy()`, `.tcp_nodelay(true)`, `.pool_max_idle_per_host(16)`, `.connect_timeout(10s)`) khỏi `build_proxied_http_client`. Chỉ định tuyến `film4k.net` / `fiml4k.fun` qua proxy (trừ khi bật `UPSTREAM_PROXY_ALL=1`); kiểm tra `is_valid_remote_url` trên mọi bước chuyển hướng. |
| **BE-02** / **ADM-03** / **WEB-07** | **HIGH** | [backend/Cargo.toml:14](file:///Users/kuminhdey/Downloads/webproxy/backend/Cargo.toml#L14), [backend/src/lib.rs:146-380](file:///Users/kuminhdey/Downloads/webproxy/backend/src/lib.rs#L146-L380), [backend/src/proxy.rs](file:///Users/kuminhdey/Downloads/webproxy/backend/src/proxy.rs) | Thiếu nén HTTP, thiếu `Cache-Control` / `ETag` cho `/assets/*` và API, `spa_page_handler` đọc đĩa `index.html` mỗi request. | Bật `tower-http` `CompressionLayer` (`br`/`gzip`/`deflate`, `Precise(4)`, bỏ qua ảnh/video/audio/ndjson/`<128B`); gắn `Cache-Control` phân tầng (`/assets/*` `max-age=31536000, immutable`, `/index.html`/`/sw.js` `no-cache`, public API `max-age=30, stale-while-revalidate=120`, `/api/admin/*` `no-store, private`, `/api/proxy/image` `max-age=604800, immutable`); weak `ETag` + `304`; cache RAM `index.html` theo `mtime`; gắn `Server-Timing`. |
| **BE-03** | **HIGH** | [backend/src/playlist_cache.rs:167-750](file:///Users/kuminhdey/Downloads/webproxy/backend/src/playlist_cache.rs#L167-L750), [backend/src/admin.rs](file:///Users/kuminhdey/Downloads/webproxy/backend/src/admin.rs) | Bộ đệm RAM `PlaylistCache.cache` bị bỏ không, hàm `async` gọi syscall chặn `.exists()`/`.metadata()`, thiếu singleflight và pre-warm sub-playlist. | Nối luồng RAM LRU+TTL (`512` mục / `32 MiB`, theo dõi LRU không khóa ghi bằng `AtomicU64`), chuyển sang `tokio::fs::try_exists`/`metadata`, thêm singleflight coalescing, nạp trước song song (`SUB_PLAYLIST_CONCURRENCY=6`) cho `v*.m3u8`/`a*.m3u8`/`s*.m3u8`, xóa sạch RAM khi `clear_slug_all`/`admin_cache_clear`/`?refresh=1`. |
| **BE-04** | **HIGH** | [backend/src/db.rs:154-510](file:///Users/kuminhdey/Downloads/webproxy/backend/src/db.rs#L154-L510), [backend/src/crawler.rs](file:///Users/kuminhdey/Downloads/webproxy/backend/src/crawler.rs) | Thiếu pragma bộ nhớ SQLite, thiếu composite indexes, `get_stats()` quét 3 lần, `crawler` ghi từng bản ghi rời rạc. | Áp dụng `cache_size=-16000`, `temp_store=MEMORY`, `mmap_size=134217728`, `synchronous=NORMAL`; bổ sung **migration v6** (`idx_movies_type_year_score`, `idx_movies_year_score`, `idx_movies_updated_at`, `idx_episodes_movie_season_ep`, cập nhật `check_health` sang v6); gộp `get_stats()` thành 1 truy vấn; gom batch `upsert_movies_batch_with_fence`. |
| **BE-05 / BE-06 / BE-07 / BE-08** | **MEDIUM / LOW** | [backend/src/lib.rs:146-285](file:///Users/kuminhdey/Downloads/webproxy/backend/src/lib.rs#L146-L285), [backend/src/proxy.rs](file:///Users/kuminhdey/Downloads/webproxy/backend/src/proxy.rs), [backend/tests/api_tests.rs](file:///Users/kuminhdey/Downloads/webproxy/backend/tests/api_tests.rs) | CORS mặc định mở rộng mọi `https://*`, `.unwrap_or_default()` nuốt lỗi DB, phản hồi lỗi upstream lộ raw body, thiếu `DefaultBodyLimit`, 4 test phụ thuộc DNS thực bị sinkhole `198.18.0.0/15`. | Siết chặt `is_allowed_cors_origin` (chỉ chấp nhận `ALLOWED_FRONTEND_ORIGINS` / `SITE_URL` / localhost); trả lỗi có cấu trúc khi DB lỗi; giới hạn body admin `256 KiB`; ẩn chi tiết body upstream lỗi; tách test kiểm tra DNS xác định (`76/76` Rust test pass). |

### 3.2. Hạng Mục Frontend, Player & Admin UX (`perf/frontend-load-video-speed` -> `151d246`, `0e151a2`, `b882e82`)

| Mã | Mức độ | Vị trí (`file:line`) | Vấn đề phát hiện | Bản sửa đã tích hợp & kiểm chứng |
|---|---|---|---|---|
| **FE-01** | **HIGH** | [frontend/package.json:14](file:///Users/kuminhdey/Downloads/webproxy/frontend/package.json#L14) | `dompurify ^3.4.17` dính 2 lỗ hổng High (`GHSA-qm7q-q8h9-jg8q`, `GHSA-hrxw-jjj6-2g2j`). | Nâng cấp `dompurify` lên `^3.5.1`; `npm audit --omit=dev` đạt **`0 vulnerabilities`**. |
| **FE-02 / FE-05 / ADM-02** | **HIGH** | [frontend/index.html:23-125](file:///Users/kuminhdey/Downloads/webproxy/frontend/index.html#L23-L125), [frontend/src/main.tsx:7-32](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/main.tsx#L7-L32), [frontend/public/sw.js:1-130](file:///Users/kuminhdey/Downloads/webproxy/frontend/public/sw.js#L1-L130), [frontend/src/api.ts](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/api.ts), [frontend/src/App.tsx](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/App.tsx) | Font chặn FCP, `getHome()` chờ tuần tự `hoat-hinh`, thiếu prefetch theo route, SW `controllerchange` ép reload đúp ở lần truy cập đầu tiên. | Chuyển Google Fonts sang `preload` + `onload` + `<noscript>` (thêm weight `500`); thêm bootstrap prefetch sớm `/api/home`, Hero LCP `<link rel="preload" as="image">`, `/api/movies/:slug`, và `master.m3u8` (hỗ trợ cả `tap-N` lẫn `sX-tap-Y`); khử trùng lặp `inFlightRequests`; tách chunk `CatalogView`/`HistoryPage`/`MyListPage`/`MovieTableView`; chặn reload SW lần đầu bằng `hadExistingController`; chuyển `/assets/*` sang cache-first (`bofilm-shell-v6`) và reset `bofilm_cache_healed` sau mount. |
| **FE-03 / FE-07 / FE-08 / #53** | **HIGH** | [frontend/src/components/VideoPlayer.tsx:2390-2510](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/components/VideoPlayer.tsx#L2390-L2510), [frontend/src/utils/hlsLoader.ts:165-250](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/utils/hlsLoader.ts#L165-L250), [frontend/src/utils/manifestPrefetch.ts](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/utils/manifestPrefetch.ts), [frontend/src/utils/episode.ts](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/utils/episode.ts), [frontend/src/index.css](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/index.css) | `onTimeUpdate` re-render cả cây 5,095 dòng 4 lần/giây; tĩnh hóa `vendor-hls` (`592 kB`); thiếu tuning HLS TTFF & prefetch tập kế; lỗi đua thứ tự `pLoader` đồng bộ bị bắt ở Phase B (`#53`). | Tách tải động `import('hls.js')` (preload sớm trên Detail/Watch/hover); tinh chỉnh `Hls` (`enableWorker`, `startFragPrefetch`, `maxBufferLength: 30`, `capLevelToPlayerSize: true`, timeout chuẩn); prefetch tập kế khi vượt 75%; cập nhật thanh tiến trình bằng ref + giảm React render xuống 1 lần/giây; đưa `<style>` tĩnh ra `index.css`; tách `parseEpisodeNumber`; **trì hoãn bất đồng bộ `pLoader` + đăng ký mọi `hls.on` & `attachMedia` trước `loadSource`** (`b882e82` + 2 test hồi quy). |
| **FE-04** | **HIGH** | [frontend/src/utils.ts](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/utils.ts), [frontend/src/components/HeroBanner.tsx](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/components/HeroBanner.tsx), [frontend/src/components/MovieCard.tsx](file:///Users/kuminhdey/Downloads/webproxy/frontend/src/components/MovieCard.tsx) | Tải ảnh TMDB `original` cho thẻ nhỏ; Hero ưu tiên ảnh dọc; `MovieCard` không `memo` và gọi `JSON.parse` + đăng ký 2 listener `window` trên mỗi thẻ. | Tối ưu `getImageUrl` + `getTmdbSrcSet` (`w185`/`w342`/`w500`/`w780`/`w1280`); ưu tiên backdrop ngang trên `HeroBanner` (`loading="eager"`, `fetchPriority="high"`); dùng `useSyncExternalStore` tập trung cho Favorites + `React.memo(MovieCard)` + hover/focus prefetch. |
| **WEB-01..WEB-12** | **HIGH / MEDIUM** | `VideoPlayer.tsx`, `Header.tsx`, `WatchPage.tsx`, `HeroBanner.tsx`, `HistoryPage.tsx`, `MyListPage.tsx`, `EpisodeSelector.tsx`, `App.tsx` | Suffix `/98` không hợp lệ trong Tailwind v3 làm popover trong suốt; Watch CLS `0.3983`; Mobile Hero controls bị BottomNav che; timer double-tap `220ms` xung đột `380ms`; upload `.vtt` chồng phụ đề HLS; thiếu phím `0-9`/`I`/`D`; thiếu `h1` trên WatchPage & `window.confirm` trên HistoryPage; thiếu alias `/danh-sach-cua-toi`; chồng lấp Resume/Stats & cắt chữ tab Settings. | Thay bằng `bg-[#0a180b]/[0.98]` & `bg-[#060b05]/[0.98]`; đồng bộ skeleton WatchPage (`CLS: 0.0011`); nâng Hero controls lên `bottom-20 sm:bottom-6`; đồng bộ timer tap `340ms`; tắt track phụ đề HLS (`subtitleTrack = -1`) khi nạp `.vtt` tùy chỉnh; thêm phím `Digit0..9`, `KeyI`, `KeyD`; nâng cấp ngữ nghĩa `<h1>`/`<h2>` + native `<dialog>` Tab-trapped; hỗ trợ `/danh-sach-cua-toi`; tách vị trí Resume/Stats, mở rộng menu Settings `sm:w-[352px]` + bỏ icon loa sai; nâng touch target `>=44px`. |
| **FE-06 / ADM-01,04,05,06,07** | **HIGH / MEDIUM / LOW** | `AdminToast.tsx`, `AdminTaskTerminal.tsx`, `AdminConfirmDialog.tsx`, `AdminMovieFormModal.tsx`, `AdminDashboard.tsx`, `AdminCrawlerControls.tsx` | Mobile Toast `top-20` đè lên nút header; thiếu bộ lọc cấp độ log trong Terminal; `Tab` thoát ra khỏi `<dialog>`; gọi đúp `/api/admin/stats` khi login + giữ fallback `sessionStorage` token; còn backtick Markdown thô. | Đổi Toast thành `top-32 sm:top-20` (`+11px` khoảng thoáng trên mobile); thêm 5 nút lọc cấp độ log (`>=44x44px`, `aria-pressed`); thêm bẫy `Tab`/`Shift+Tab` xoay vòng trong mọi `<dialog>`; bỏ `cookieProbe` dư thừa & fallback token `sessionStorage`, thêm `confirmBusyRef`; gỡ 100% ký tự backtick thô. |

> **Ghi chú hạng mục ngoài phạm vi sản phẩm chính (`INF-01..INF-03`, mức Medium/Low):** `custom_player_server.js`, `crawler_service.py`, `crawler_service.js` và các script debug rời ở thư mục gốc đã được loại trừ khỏi container production bằng `.dockerignore:1-37`; có thể dọn dẹp hoặc yêu cầu bắt buộc `PLAYER_SERVER_TOKEN` ở đợt bảo trì sau nếu còn duy trì công cụ cục bộ này.

### 3.3. Kết Quả Build & Bộ Kiểm Thử Tự Động Tích Hợp Trên `main` (`6da5c03`)

| Bộ kiểm thử / Build | Lệnh thực thi trực tiếp (Inline) | Kết quả | Chi tiết xác thực |
|---|---|---|---|
| **TypeScript Strict** | `cd frontend && npx tsc --noEmit --incremental false` | **PASS** | `0` lỗi, `0` cảnh báo unused locals/parameters |
| **Frontend Unit Tests** | `cd frontend && npm test` | **PASS** | **`12 / 12` PASS** (gồm 2 test hồi quy mới `hlsPrefetchOrdering.test.mjs`) |
| **Frontend Security Audit** | `cd frontend && npm audit --omit=dev` | **PASS** | **`0 vulnerabilities`** (`dompurify ^3.5.1`) |
| **Vite Production Bundle** | `cd frontend && npm run build` | **PASS** | `index.js` `92.52 kB` (`23.82 kB` gz, giảm `-17.0%` so với `111.48 kB`); `index.css` `67.55 kB` (`11.91 kB` gz); `WatchPage` `124.80 kB`; `vendor-hls` `592.63 kB` (tải động) |
| **Rust Clippy Strict** | `cargo clippy --all-targets -- -D warnings` | **PASS** | `0` cảnh báo, `0` lỗi |
| **Rust Unit + Integration** | `cargo test -- --test-threads=1` | **PASS** | **`76 passed` (`53` unit + `23` integration), `0` failed**, `1` ignored |
| **Rust Debug & Release** | `cargo build && cargo build --release` | **PASS** | `target/debug/webproxy_backend` (`44 MB`), `target/release/webproxy_backend` (`7.6 MB`, LTO + strip) |
| **Ops & Backup/Restore Suite** | `bash scripts/test_ops_scripts.sh` | **PASS** | **`9 / 9` ops tests + `7 / 7` Python runtime alert tests PASS** |

---

## 4. Ma Trận Kiểm Chứng Hành Vi Người Dùng Thật (Phase B — 100% PASS)

### 4.1. Bảng Điểm Taste Skill 2.5 & UI/UX Pro Max (Trước -> Sau)

| Khu vực đánh giá | Hạng mục chấm điểm | Phase A (`0fca201`) | Phase B (`6da5c03`) | Chênh lệch |
|---|---|---:|---:|---:|
| **Public Web & Player** | Taste 2.5 — Visual Craft & Palette | 7.5 / 10 | **9.6 / 10** | `+2.1` |
| **Public Web & Player** | Taste 2.5 — Layout & One-Screen Hero | 8.0 / 10 | **9.6 / 10** | `+1.6` |
| **Public Web & Player** | Taste 2.5 — Motion & Reduced Motion | 8.5 / 10 | **9.5 / 10** | `+1.0` |
| **Public Web & Player** | Taste 2.5 — Performance Budget (`perf.md`) | 5.5 / 10 | **9.6 / 10** | `+4.1` |
| **Public Web & Player** | UI/UX Pro Max — Accessibility (WCAG 2.1/2.2 AA) | 7.5 / 10 | **9.5 / 10** | `+2.0` |
| **Public Web & Player** | UI/UX Pro Max — Touch & Mobile UX (`390x844`) | 7.0 / 10 | **9.5 / 10** | `+2.5` |
| **Public Web & Player** | **Điểm tổng hợp Web & Player** | **7.3 / 10** | **9.6 / 10** | **`+2.3`** |
| **Admin Panel (`/admin`)** | Avocado Cinema Palette & Taste 2.5 | 9.5 / 10 | **10.0 / 10** | `+0.5` |
| **Admin Panel (`/admin`)** | WCAG AA Contrast, Touch & Keyboard Trap | 9.5 / 10 | **10.0 / 10** | `+0.5` |
| **Admin Panel (`/admin`)** | Responsive Layout (`1440` / `768` / `390`) | 8.5 / 10 | **10.0 / 10** | `+1.5` |
| **Admin Panel (`/admin`)** | Admin Auth, Security & Session UX | 9.0 / 10 | **9.8 / 10** | `+0.8` |
| **Admin Panel (`/admin`)** | Admin Operations, CRUD & Task Terminal | 9.0 / 10 | **9.8 / 10** | `+0.8` |
| **Admin Panel (`/admin`)** | Hiệu năng Tải Trang & Caching (`/admin`) | 6.0 / 10 | **9.8 / 10** | `+3.8` |
| **Admin Panel (`/admin`)** | **Điểm tổng hợp Admin Panel** | **8.6 / 10** | **9.9 / 10** | **`+1.3`** |

### 4.2. Ma Trận Hành Vi Public Storefront (S1–S15)

| Mã | Hành vi kiểm thử thực tế | Phase B | Bằng chứng xác nhận |
|---|---|---|---|
| **S1–S3** | Hero 1 màn hình (`1440x900`), Pause/Resume, Dots, `<a href>`, `prefers-reduced-motion: reduce` | **PASS** | `heroHeight: 836px`, không lộ heading kế, `reducedMotion` dừng chuyển slide đúng chuẩn |
| **S4** | Hero controls trên Mobile (`390x844`) nổi trên BottomNav (`WEB-04`) | **PASS** | Thanh điều khiển hiển thị hoàn chỉnh trên thanh điều hướng đáy ([phaseB_12](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_12_mobile_home_390x844.png)) |
| **S5–S8** | Kệ Anime/TV không trùng lặp; điều hướng `<a href>` + `aria-current`; FilterBar (`latest`/`year_desc`/`score`/`name_asc` + Reset); chuyển Grid/Table | **PASS** | `0` trùng lặp Anime/TV; 4 kiểu sắp xếp chuẩn xác; nút Grid/Table `>=44px` trên mobile |
| **S9–S10** | Phân trang & Live Search (Tiếng Việt, Tiếng Anh, rỗng + Reset, XSS probe, `Enter`/`Escape`, Clear, input `16px` mobile) | **PASS** | Chặn tuyệt đối XSS (`0` img/alert), `Enter` hủy dropdown sạch sẽ, không zoom iOS |
| **S11–S12** | Danh sách yêu thích (Header badge cập nhật tức thì -> `/yeu-thich` & alias `/danh-sach-cua-toi` -> lưu qua reload -> xóa) | **PASS** | Cả `/yeu-thich` và `/danh-sach-cua-toi` hiển thị đúng `Phim Yêu Thích Của Bạn` (`WEB-10`) |
| **S13** | Tiếp tục xem & Lịch sử xem (`/lich-su`) + Xóa sạch `bofilm_resume_*` (`WEB-09`) | **PASS** | Dùng native `<dialog>` thay `window.confirm`, `0` nút thiếu nhãn, `0` chữ `<12px`, `44x44px` |
| **S14–S15** | Trang chi tiết phim lẻ & phim bộ (Server tabs, tập phim, phim liên quan, SPA Back/Forward) + Responsive `1440`/`768`/`390` | **PASS** | `0px` tràn ngang, `0` phần tử tím/violet, `0` lỗi tương phản, `0` ảnh vỡ, `0` target `<24px` |

### 4.3. Ma Trận Toàn Bộ 20 Tính Năng Video Player (P1–P20)

| Mã | Tính năng Video Player | Phase B | Bằng chứng xác nhận |
|---|---|---|---|
| **P1–P2** | Play / Pause (nút, click video, `Space`, `K`) & Đồng hồ `tabular-nums` | **PASS** | Chuyển trạng thái chính xác mọi đường dẫn; timestamp hiển thị trên cả Desktop & Mobile |
| **P3–P6** | Thanh tua (kéo, hover preview, `ArrowLeft`/`ArrowRight`), `-10s` (`J`), `+10s` (`L`), nhảy phần trăm **`0-9` (`WEB-08`)**, chạm đúp Mobile **`±10s` (`WEB-05`)** | **PASS** | `Digit5` nhảy đúng `18.14s` (50%), chạm đúp mobile tua chính xác lên `30.47s`, vùng chạm seekbar `>=44px` |
| **P7** | Tắt tiếng (`M`), thanh âm lượng (`ArrowUp`/`ArrowDown`) | **PASS** | Đồng bộ volume chính xác, không lỗi giao diện |
| **P8** | Menu Cài đặt 4 tab (Desktop popover + Mobile bottom sheet, không đè EpisodeSelector, nền đặc **`WEB-01`**, không cắt chữ **`WEB-11`**) | **PASS** | Nền `rgba(10, 24, 11, 0.98)` sắc nét trên cả Desktop & Mobile ([phaseB_07](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_07_desktop_player_4tab_settings.png), [phaseB_14](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_14_mobile_player_settings_sheet.png)) |
| **P9–P10** | Chọn chất lượng (`Auto`/`1080p`/`720p` + lưu sau reload) & Tốc độ (`0.5x..2x` + giữ cao độ Pitch + lưu sau reload) | **PASS** | Lưu và phục hồi đúng `720p` và `1.5x` sau khi tải lại trang |
| **P11** | Phụ đề (track HLS, tải lên `.vtt` tùy chỉnh, cỡ chữ/màu/độ trễ) — chống chồng 2 phụ đề **`WEB-06`** | **PASS** | Tải `.vtt` tự tắt track HLS (`showingTextTracks: 1`, [phaseB_08](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_08_desktop_player_fx_tab.png)) |
| **P12–P14** | Chế độ Tiết kiệm dữ liệu (Audio-Only), Khuếch đại âm thanh (`100–200%`), Night Mode DRC, Equalizer 4 cấu hình, Bộ lọc màu Video (Cinema/Vivid/Warm/Night + Reset + lưu sau reload) | **PASS** | `hls.nextLevel` hạ mức thấp nhất khi bật Audio-Only; `150% Boost` & bộ lọc `Warm` bền vững qua reload; toast không còn hiện sai biểu tượng loa (`WEB-11`) |
| **P15** | Ambient Glow, Chế độ rạp (`T` / `Esc`), Làm tối nền (**`D` — `WEB-08`**), PiP, Toàn màn hình (`F`) | **PASS** | Phím `KeyD` bật/tắt Dimmer chuẩn xác, `0` màu tím/violet |
| **P16–P18** | Ngăn chọn tập, Tập tiếp theo, Tự chuyển tập, Chuyển Server & **Tự động Failover khi gặp `403`**, Nút Tải lại khôi phục Web Audio | **PASS** | Failover tự động `403` -> `?server=1` đạt `readyState: 4`; Reload sau khi bật Boost/EQ đạt `readyState: 4` với `0` lỗi console (`InvalidStateError`) |
| **P19–P20** | Stats for Nerds (**`I` — `WEB-08`**), Stream Health, tách vị trí Resume Prompt (**`WEB-11`**), Hộp thoại Phím tắt `<dialog>` (`?`/`Esc`), Chia sẻ kèm mốc thời gian (`?t=`) | **PASS** | `KeyI` bật/tắt Stats; Stats góc trên-trái và Resume Prompt góc dưới-trái hoàn toàn tách biệt ([phaseB_09](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_09_desktop_player_stats_health.png)) |

### 4.4. Ma Trận Hành Vi Admin Panel (`/admin`)

| Nhóm kiểm thử | Hành vi kiểm chứng trên Chrome (`1440`/`768`/`390`) | Phase B | Bằng chứng xác nhận |
|---|---|---|---|
| **Auth & Security** | Submit rỗng, sai mật khẩu (`401`), khóa brute-force lần 6 (`429`, `Retry-After: 900`), nút hiện mật khẩu (`44x44px`), đăng nhập `Enter`, cookie `HttpOnly; SameSite=Strict; Path=/api/admin` (`0` raw token Web Storage), bền vững qua reload, đăng xuất (`0` lỗi `401` sau thoát), 1 lời gọi stats khi login (`ADM-06`) | **PASS** | `statsCallsDuringLogin: 1`, `hasRawTokenInStorage: false`, `postLogout401Count: 0` ([phase_b_08](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_08_rate_limit_429_desktop.png)) |
| **Telemetry & Clock** | 5 thẻ Stats (`database_bytes: 619,296 B > 0`), badge `has_cached_m3u8` chính xác, chu kỳ `"mỗi 1 giờ"`, `<AdminClock />` cập nhật độc lập `0` DOM mutation trên `tbody` | **PASS** | `tbodyMutationCountDuringClockTick: 0`, `0` backtick Markdown (`ADM-07`) |
| **Crawler & Cache** | Xác nhận modal Cancel/Confirm, chế độ hợp lệ (`latest`/`full`/`warmup`) & không hợp lệ (`400`), trạng thái `disabled` khi crawler chạy, xóa cache theo phim & toàn bộ, giả lập HTTP `500` hiển thị Toast đỏ `role="alert"` (không Toast xanh giả), Mobile Toast dưới header (`ADM-01`) | **PASS** | Mobile `toastTop: 128px` > `headerBottom: 117px` (`+11px` khoảng thoáng, [phase_b_06](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_06_dashboard_mobile_390x844.png)) |
| **CRUD, Pagination & Terminal** | Tìm kiếm, 4 chế độ sắp xếp, phân trang `?page=2` -> `"Xem"` -> `Back` giữ nguyên Trang 2, Create/Edit/Delete + validation lỗi nhập, **5 bộ lọc cấp độ log Terminal (`ADM-04`)** + xuất `.jsonl` hợp lệ, **bẫy focus `Tab`/`Shift+Tab` trong `<dialog>` (`ADM-05`)** | **PASS** | Bộ lọc `Error` (`1/1`), `Success` (`6/6`) đạt `>=44x44px` ([phase_b_04](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_04_terminal_filters_desktop_1440x900.png)); `Tab`/`Shift+Tab` 100% nằm gọn trong `<dialog>` |
| **Responsive & WCAG AA** | `1440x900`, `768x1024`, `390x844` (25 stacked cards trên mobile) | **PASS** | `0px` tràn ngang, `0` lỗi tương phản trên `1,178` phần tử, `0` nút `<44x44px` trên `420` controls, `0` violet/emoji/macOS dots ([phase_b_05](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_05_dashboard_tablet_768x1024.png), [phase_b_07](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_07_mobile_cards_390x844.png)) |

### 4.5. Kho Ảnh Chụp & Dữ Liệu Thực Chứng (Screenshots & Telemetry)

- **Web & Video Player (Phase B):**
  - Phát HLS thực tế (`ram_hit` + `br`, `746ms` warm TTFF): [phaseB_05b_desktop_watch_fixture_playing.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_05b_desktop_watch_fixture_playing.png)
  - Menu Cài đặt 4 tab nền đặc không cắt chữ: [phaseB_07_desktop_player_4tab_settings.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_07_desktop_player_4tab_settings.png)
  - Tab FX nâng cao, 1 phụ đề duy nhất & Toast sạch: [phaseB_08_desktop_player_fx_tab.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_08_desktop_player_fx_tab.png)
  - Stats for Nerds, Stream Health & Resume Prompt tách biệt: [phaseB_09_desktop_player_stats_health.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_09_desktop_player_stats_health.png)
  - Mobile `390x844` Hero controls trên thanh điều hướng đáy: [phaseB_12_mobile_home_390x844.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_12_mobile_home_390x844.png)
  - Mobile `390x844` Settings Bottom Sheet nền đặc + double-tap seek: [phaseB_14_mobile_player_settings_sheet.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/phaseB_14_mobile_player_settings_sheet.png)
  - Dữ liệu JSON đo đạc: [telemetry_baseline.json](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/telemetry_baseline.json) | [telemetry_after.json](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/telemetry_after.json)
- **Admin Panel (Phase B):**
  - Dashboard Desktop `1440x900`: [phase_b_02_dashboard_desktop_1440x900.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_02_dashboard_desktop_1440x900.png)
  - Task Terminal kèm 5 bộ lọc cấp độ log: [phase_b_04_terminal_filters_desktop_1440x900.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_04_terminal_filters_desktop_1440x900.png)
  - Tablet `768x1024`: [phase_b_05_dashboard_tablet_768x1024.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_05_dashboard_tablet_768x1024.png)
  - Mobile `390x844` Toast nằm dưới header (`+11px`): [phase_b_06_dashboard_mobile_390x844.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_06_dashboard_mobile_390x844.png)
  - Mobile `390x844` Stacked Movie Cards: [phase_b_07_mobile_cards_390x844.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_07_mobile_cards_390x844.png)
  - Brute-force Rate Limit (`429`): [phase_b_08_rate_limit_429_desktop.png](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_08_rate_limit_429_desktop.png)
  - Dữ liệu JSON đo đạc: [phase_a_telemetry.json](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_a_telemetry.json) | [phase_b_telemetry.json](file:///Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/phase_b_telemetry.json)

---

## 5. Xác Nhận Toàn Vẹn Git, Cơ Sở Dữ Liệu & Môi Trường Thực Thi

- **Trạng thái Git (`main`):**
  - `HEAD` cục bộ tại **`6da5c03`** (`ahead 7` so với `origin/main` — **chưa đẩy lên remote** theo đúng yêu cầu).
  - Chuỗi lịch sử tích hợp sạch: `91dcdb7` (`perf/backend-video-speed` `710a535`) -> `856b3fc` (`perf/frontend-load-video-speed` `151d246`..`0e151a2`) -> `6da5c03` (`fix(player)` `b882e82`).
  - `0` tệp nguồn theo dõi bị chỉnh sửa dở dang (`git status -sb` sạch hoàn toàn ở toàn bộ tệp tracked; chỉ chứa các báo cáo & ảnh chụp kiểm toán Vòng 2 trong `docs/`).
- **Toàn vẹn Cơ Sở Dữ Liệu Gốc (SHA-256 trước và sau giống hệt 100%):**
  - `movies.db`: `23eae89d2d9e8719a9ef5737e5017e50f5226d6fb7d121a33a070dc480e9ad76`
  - `film4k.db`: `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`
- **Môi trường & Tiến trình kiểm thử:**
  - `0` tiến trình `webproxy_backend` tồn dư (`pgrep -fl webproxy_backend` trống).
  - Các cổng kiểm thử `18101`, `18102` hoàn toàn giải phóng (`lsof` sạch), toàn bộ tệp đệm `/tmp/.ag_buf_*` và DB tạm `/tmp/audit_v2_*` đã được dọn sạch.
