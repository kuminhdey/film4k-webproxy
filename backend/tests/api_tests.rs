use reqwest::{Client, StatusCode};
use webproxy_backend::{
    admin::AdminService,
    crawler::CrawlerService,
    create_app,
    db::Database,
    models::{
        AudioTrack, BySlugsResponse, Episode, HomeResponse, Movie, MoviesResponse, RecommendationsResponse,
        SearchSuggestResponse, ServerSource, Source, SubtitleTrack,
    },
    proxy::is_valid_remote_url,
    AppState,
};

async fn spawn_test_server() -> (String, Database) {
    let (base_url, db, _cache_dir) = spawn_test_server_isolated().await;
    (base_url, db)
}

async fn spawn_test_server_isolated() -> (String, Database, std::path::PathBuf) {
    static TEST_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = TEST_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let cache_dir = std::env::temp_dir().join(format!(
        "webproxy_api_test_playlists_{}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        seq
    ));
    let db = Database::new_in_memory().expect("Failed to create in-memory database");

    // Seed test movies
    let movies = vec![
        Movie {
            id: None,
            slug: "interstellar".to_string(),
            movie_type: "movie".to_string(),
            title_vi: Some("Hố Đen Tử Thần".to_string()),
            title_en: Some("Interstellar".to_string()),
            year: Some(2014),
            quality: Some("4K UHD".to_string()),
            score: Some(8.7),
            genres: vec!["Sci-Fi".to_string(), "Adventure".to_string(), "Drama".to_string()],
            country: Some("US".to_string()),
            poster: Some("https://example.com/interstellar.jpg".to_string()),
            backdrop: Some("https://example.com/interstellar_bg.jpg".to_string()),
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
                    label: "Server VIP 1".to_string(),
                    hls_url: "https://film4k.net/api/hls/interstellar.m3u8".to_string(),
                    proxy_stream_url: None,
                }],
                servers: vec![ServerSource {
                    id: Some(serde_json::json!("srv-1")),
                    label: "Server VIP 1".to_string(),
                    hls_url: "https://film4k.net/api/hls/interstellar.m3u8".to_string(),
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
                hls_url: "https://film4k.net/api/hls/interstellar.m3u8".to_string(),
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
        },
        Movie {
            id: None,
            slug: "breaking-bad".to_string(),
            movie_type: "tv".to_string(),
            title_vi: Some("Biến Chất".to_string()),
            title_en: Some("Breaking Bad".to_string()),
            year: Some(2008),
            quality: Some("1080p".to_string()),
            score: Some(9.5),
            genres: vec!["Crime".to_string(), "Drama".to_string(), "Thriller".to_string()],
            country: Some("US".to_string()),
            poster: Some("https://example.com/bb.jpg".to_string()),
            backdrop: Some("https://example.com/bb_bg.jpg".to_string()),
            overview: Some("A high school chemistry teacher diagnosed with cancer...".to_string()),
            total_episodes: Some(62),
            stream: None,
            episodes: vec![
                Episode {
                    id: None,
                    movie_slug: "breaking-bad".to_string(),
                    season: 1,
                    episode: 1,
                    title: Some("Pilot".to_string()),
                    runtime: Some(58),
                    still: None,
                    sources: vec![Source {
                        label: "Server 1".to_string(),
                        hls_url: "https://film4k.net/api/hls/bb_s1e1.m3u8".to_string(),
                        proxy_stream_url: None,
                    }],
                    servers: vec![],
                    subtitles: vec![],
                    audio_tracks: vec![],
                },
                Episode {
                    id: None,
                    movie_slug: "breaking-bad".to_string(),
                    season: 1,
                    episode: 2,
                    title: Some("Cat's in the Bag...".to_string()),
                    runtime: Some(48),
                    still: None,
                    sources: vec![Source {
                        label: "Server 1".to_string(),
                        hls_url: "https://film4k.net/api/hls/bb_s1e2.m3u8".to_string(),
                        proxy_stream_url: None,
                    }],
                    servers: vec![],
                    subtitles: vec![],
                    audio_tracks: vec![],
                },
            ],
            servers: vec![],
            subtitles: vec![],
            audio_tracks: vec![],
        },
        Movie {
            id: None,
            slug: "inception".to_string(),
            movie_type: "movie".to_string(),
            title_vi: Some("Kẻ Đánh Cắp Giấc Mơ".to_string()),
            title_en: Some("Inception".to_string()),
            year: Some(2010),
            quality: Some("4K UHD".to_string()),
            score: Some(8.8),
            genres: vec!["Action".to_string(), "Sci-Fi".to_string(), "Adventure".to_string()],
            country: Some("US".to_string()),
            poster: Some("https://example.com/inception.jpg".to_string()),
            backdrop: Some("https://example.com/inception_bg.jpg".to_string()),
            overview: Some("A thief who steals corporate secrets through dream-sharing...".to_string()),
            total_episodes: Some(1),
            stream: None,
            episodes: vec![Episode {
                id: None,
                movie_slug: "inception".to_string(),
                season: 1,
                episode: 1,
                title: Some("Full Movie".to_string()),
                runtime: Some(148),
                still: None,
                sources: vec![Source {
                    label: "Server 1".to_string(),
                    hls_url: "https://film4k.net/api/hls/inception.m3u8".to_string(),
                    proxy_stream_url: None,
                }],
                servers: vec![],
                subtitles: vec![],
                audio_tracks: vec![],
            }],
            servers: vec![],
            subtitles: vec![],
            audio_tracks: vec![],
        },
        Movie {
            id: None,
            slug: "oppenheimer".to_string(),
            movie_type: "movie".to_string(),
            title_vi: Some("Oppenheimer".to_string()),
            title_en: Some("Oppenheimer".to_string()),
            year: Some(2023),
            quality: Some("4K UHD".to_string()),
            score: Some(8.9),
            genres: vec!["Biography".to_string(), "Drama".to_string(), "History".to_string()],
            country: Some("US".to_string()),
            poster: Some("https://example.com/oppenheimer.jpg".to_string()),
            backdrop: Some("https://example.com/oppenheimer_bg.jpg".to_string()),
            overview: Some("The story of American scientist J. Robert Oppenheimer...".to_string()),
            total_episodes: Some(1),
            stream: None,
            episodes: vec![Episode {
                id: None,
                movie_slug: "oppenheimer".to_string(),
                season: 1,
                episode: 1,
                title: Some("Full Movie".to_string()),
                runtime: Some(180),
                still: None,
                sources: vec![Source {
                    label: "Server 1".to_string(),
                    hls_url: "https://film4k.net/api/hls/oppenheimer.m3u8".to_string(),
                    proxy_stream_url: None,
                }],
                servers: vec![],
                subtitles: vec![],
                audio_tracks: vec![],
            }],
            servers: vec![],
            subtitles: vec![],
            audio_tracks: vec![],
        },
    ];

    for m in &movies {
        db.upsert_movie(m).expect("Failed to insert seed movie");
    }

    let playlist_cache = webproxy_backend::PlaylistCacheService::new(&cache_dir);
    let crawler = CrawlerService::new(db.clone()).with_playlist_cache(playlist_cache.clone());
    let admin = AdminService::with_password("test-admin-secret-key-42");
    let state = AppState::new(db.clone(), crawler)
        .with_playlist_cache(playlist_cache)
        .with_admin(admin);

    let app = create_app(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("Failed to bind to local port");
    let addr = listener.local_addr().expect("Failed to get local address");

    tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("Server terminated unexpectedly");
    });

    (format!("http://{}", addr), db, cache_dir)
}

async fn login_admin(client: &Client, base_url: &str) -> String {
    let response = client.post(format!("{}/api/admin/login", base_url))
        .json(&serde_json::json!({"password":"test-admin-secret-key-42"}))
        .send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json::<serde_json::Value>().await.unwrap()["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn test_api_health() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    let resp = client
        .get(format!("{}/api/health", base_url))
        .send()
        .await
        .expect("Failed to execute health request");

    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.text().await.expect("Failed to read response body");
    assert_eq!(body, "OK");
}

#[tokio::test]
async fn test_api_movies_pagination_and_filters() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    // 1. Default query (returns all 4 seeded movies)
    let resp = client
        .get(format!("{}/api/movies", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 4);
    assert_eq!(data.movies.len(), 4);
    assert_eq!(data.limit, 24);
    assert_eq!(data.offset, 0);

    // 2. Pagination: limit = 2
    let resp = client
        .get(format!("{}/api/movies?limit=2", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 4);
    assert_eq!(data.movies.len(), 2);
    assert_eq!(data.limit, 2);
    assert_eq!(data.offset, 0);
    let first_page_slugs: Vec<String> = data.movies.iter().map(|m| m.slug.clone()).collect();

    // 3. Pagination: limit = 2, offset = 2
    let resp = client
        .get(format!("{}/api/movies?limit=2&offset=2", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 4);
    assert_eq!(data.movies.len(), 2);
    assert_eq!(data.limit, 2);
    assert_eq!(data.offset, 2);
    let second_page_slugs: Vec<String> = data.movies.iter().map(|m| m.slug.clone()).collect();

    // Ensure page 1 and page 2 do not overlap
    for slug in &first_page_slugs {
        assert!(!second_page_slugs.contains(slug));
    }

    // 3b. Pagination via page parameter: limit = 2, page = 2 (should calculate offset = 2)
    let resp = client
        .get(format!("{}/api/movies?limit=2&page=2", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.limit, 2);
    assert_eq!(data.offset, 2);
    let page2_slugs: Vec<String> = data.movies.iter().map(|m| m.slug.clone()).collect();
    assert_eq!(page2_slugs, second_page_slugs);

    // 4. Search text (English title)
    let resp = client
        .get(format!("{}/api/movies?search=inception", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 1);
    assert_eq!(data.movies[0].slug, "inception");

    // 5. Search text (Vietnamese title)
    let resp = client
        .get(format!("{}/api/movies?search=Biến+Chất", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 1);
    assert_eq!(data.movies[0].slug, "breaking-bad");

    // 6. Search non-existent
    let resp = client
        .get(format!("{}/api/movies?search=marvel_avengers_xyz", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 0);
    assert!(data.movies.is_empty());

    // 7. Genre filter: Sci-Fi (matches Interstellar and Inception)
    let resp = client
        .get(format!("{}/api/movies?genre=Sci-Fi", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 2);
    let slugs: Vec<String> = data.movies.iter().map(|m| m.slug.clone()).collect();
    assert!(slugs.contains(&"interstellar".to_string()));
    assert!(slugs.contains(&"inception".to_string()));

    // 8. Genre filter: Crime (matches Breaking Bad)
    let resp = client
        .get(format!("{}/api/movies?genre=Crime", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 1);
    assert_eq!(data.movies[0].slug, "breaking-bad");

    // 9. Type filter: tv
    let resp = client
        .get(format!("{}/api/movies?type=tv", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 1);
    assert_eq!(data.movies[0].slug, "breaking-bad");

    // 10. Type filter: movie
    let resp = client
        .get(format!("{}/api/movies?type=movie", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let data: MoviesResponse = resp.json().await.unwrap();
    assert_eq!(data.total, 3);
}

#[tokio::test]
async fn test_api_movie_details_and_episodes() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    // 1. Fetch multi-episode TV series
    let resp = client
        .get(format!("{}/api/movies/breaking-bad", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let movie: Movie = resp.json().await.unwrap();

    assert_eq!(movie.slug, "breaking-bad");
    assert_eq!(movie.movie_type, "tv");
    assert_eq!(movie.title_en.as_deref(), Some("Breaking Bad"));
    assert_eq!(movie.title_vi.as_deref(), Some("Biến Chất"));
    assert_eq!(movie.score, Some(9.5));
    assert_eq!(movie.episodes.len(), 2);

    let ep1 = &movie.episodes[0];
    assert_eq!(ep1.season, 1);
    assert_eq!(ep1.episode, 1);
    assert_eq!(ep1.title.as_deref(), Some("Pilot"));
    assert_eq!(ep1.runtime, Some(58));
    assert_eq!(ep1.sources.len(), 1);
    assert_eq!(ep1.sources[0].label, "Server 1");
    assert_eq!(ep1.sources[0].hls_url, "https://film4k.net/api/hls/bb_s1e1.m3u8");

    let ep2 = &movie.episodes[1];
    assert_eq!(ep2.season, 1);
    assert_eq!(ep2.episode, 2);
    assert_eq!(ep2.title.as_deref(), Some("Cat's in the Bag..."));
    assert_eq!(ep2.runtime, Some(48));

    // 2. Fetch single-episode Movie
    let resp = client
        .get(format!("{}/api/movies/interstellar", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let movie: Movie = resp.json().await.unwrap();
    assert_eq!(movie.slug, "interstellar");
    assert_eq!(movie.servers.len(), 1);
    assert_eq!(movie.servers[0].label, "Server VIP 1");
    assert_eq!(movie.subtitles.len(), 1);
    assert_eq!(movie.subtitles[0].label, "Tiếng Việt");
    assert_eq!(movie.audio_tracks.len(), 1);
    assert_eq!(movie.audio_tracks[0].label, "ENG (Stereo)");
    assert_eq!(movie.episodes.len(), 1);
    assert_eq!(movie.episodes[0].sources[0].label, "Server VIP 1");
    assert_eq!(movie.episodes[0].servers.len(), 1);
    assert_eq!(movie.episodes[0].servers[0].label, "Server VIP 1");
    assert_eq!(movie.episodes[0].subtitles.len(), 1);
    assert_eq!(movie.episodes[0].subtitles[0].label, "Tiếng Việt");
    assert_eq!(movie.episodes[0].audio_tracks.len(), 1);
    assert_eq!(movie.episodes[0].audio_tracks[0].label, "ENG (Stereo)");

    // 3. Non-existent slug returns 404 NOT_FOUND
    let resp = client
        .get(format!("{}/api/movies/non-existent-movie-slug", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let err_msg = resp.text().await.unwrap();
    assert!(err_msg.contains("Movie not found"));
}

#[tokio::test]
async fn test_api_proxy_stream_ssrf_and_valid_url() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    // 1. SSRF rejection: localhost
    let resp = client
        .get(format!("{}/api/proxy/stream", base_url))
        .query(&[("url", "http://localhost:8090/api/health")])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body = resp.text().await.unwrap();
    assert_eq!(body, "Access to internal host is denied");

    // 2. SSRF rejection: 127.0.0.1
    let resp = client
        .get(format!("{}/api/proxy/stream", base_url))
        .query(&[("url", "http://127.0.0.1:8090/api/health")])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body = resp.text().await.unwrap();
    assert_eq!(body, "Access to internal host is denied");

    // 3. SSRF rejection: private ranges (10.x, 192.168.x, 172.16.x, 169.254.x, 0.0.0.0)
    let private_ips = [
        "http://10.0.0.1/admin",
        "http://192.168.1.1/secret",
        "http://172.16.0.1/sensitive",
        "http://169.254.169.254/latest/meta-data",
        "http://0.0.0.0:8080/exploit",
    ];
    for priv_url in &private_ips {
        let resp = client
            .get(format!("{}/api/proxy/stream", base_url))
            .query(&[("url", priv_url)])
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "Target {} should be forbidden", priv_url);
    }

    // 4. Scheme validation: file:// ftp://
    let resp = client
        .get(format!("{}/api/proxy/stream", base_url))
        .query(&[("url", "file:///etc/passwd")])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 5. Missing or empty url parameter
    let resp = client
        .get(format!("{}/api/proxy/stream?url=", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 6. Direct helper function unit test for SSRF
    assert!(is_valid_remote_url("http://127.0.0.1:8080").is_err());
    assert!(is_valid_remote_url("http://localhost:3000").is_err());
    assert!(is_valid_remote_url("https://example.com").is_err()); // example.com removed from ALLOWED_DOMAINS
    assert!(is_valid_remote_url("https://film4k.net/api/hls/master.m3u8").is_ok());

    // 7. Acceptance of valid remote URL by allowlist policy
    // Calling /api/proxy/stream with an allowlisted remote URL must not be rejected
    // by the host allowlist policy (in offline/RFC-2544 sinkhole environments SafeDnsResolver
    // may still fail closed on DNS or internal IP resolution).
    let resp = client
        .get(format!("{}/api/proxy/stream", base_url))
        .query(&[("url", "https://film4k.net/api/hls/master.m3u8")])
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    assert_ne!(
        body, "Access to host is not permitted by proxy policy",
        "Allowlisted remote URL must pass host allowlist check (status: {}, body: {})",
        status, body
    );
}

#[tokio::test]
async fn test_api_proxy_stream_expired_token_auto_refresh() {
    let (base_url, db) = spawn_test_server().await;
    let client = Client::new();

    let expired_url = "https://fiml4k.fun/api/hls/Xk8FTqiOqKttOFC6h5g6M5sE7r24KCpq8ry7ajlZjlNvHtpsHmA7IVlAi_ghpn9TZ9-LBJY9HbuFOccxv__-W3PeZHuKWrq35vR6nv1bKXH25RzXre9cWDTtBQ/master.m3u8";

    // Seed movie with expired url
    let movie = Movie {
        id: None,
        slug: "spider-man-brand-new-day".to_string(),
        movie_type: "movie".to_string(),
        title_vi: Some("Người Nhện: Khởi Đầu Mới".to_string()),
        title_en: Some("Spider-Man: Brand New Day".to_string()),
        year: Some(2026),
        quality: Some("4K".to_string()),
        score: Some(8.5),
        genres: vec!["Action".to_string()],
        country: Some("US".to_string()),
        poster: None,
        backdrop: None,
        overview: None,
        total_episodes: Some(1),
        stream: Some(serde_json::Value::String(expired_url.to_string())),
        episodes: vec![],
        servers: vec![ServerSource {
            id: Some(serde_json::json!("server-vip-4k")),
            label: "Server VIP (4K CDN)".to_string(),
            hls_url: expired_url.to_string(),
            proxy_stream_url: None,
            quality: Some("4K".to_string()),
        }],
        subtitles: vec![],
        audio_tracks: vec![],
    };
    db.upsert_movie(&movie).unwrap();

    let _resp = client
        .get(format!("{}/api/proxy/stream", base_url))
        .query(&[("url", expired_url), ("slug", "spider-man-brand-new-day")])
        .send()
        .await
        .unwrap();

    // Issue #2: Public GET /api/proxy/stream is strictly read-only and must NEVER mutate the DB
    let updated_movie = db.get_movie_by_slug("spider-man-brand-new-day").unwrap().unwrap();
    assert_eq!(
        updated_movie.servers[0].hls_url, expired_url,
        "Public GET /api/proxy/stream must never update or poison stream URL in DB (#2)"
    );
}

#[tokio::test]
async fn test_local_playlist_cache_and_bytedance_direct_cdn() {
    let (base_url, _, cache_base) = spawn_test_server_isolated().await;
    let client = Client::new();

    let test_slug = "test-cached-movie";
    let playlist_dir = cache_base.join(test_slug);
    tokio::fs::create_dir_all(&playlist_dir).await.unwrap();

    let master_content = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="English",DEFAULT=YES,URI="a0.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="sub",NAME="Tiếng Việt",DEFAULT=NO,URI="s0.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=1920x1080
v0.m3u8
"#;

    let v0_content = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:25
#EXT-X-MAP:URI="https://p19-ad-site-sign-sg.tiktokcdn.com/map.image?x-expires=1824367135"
#EXTINF:24.56,
https://p16-ad-site-sign-sg.tiktokcdn.com/chunk_video_01.image?lk3s=6d71dd51&x-expires=1824366813&x-signature=valid_sig_123
#EXTINF:20.00,
https://p19-ad-site-sign-sg.tiktokcdn.com/chunk_video_02.image?lk3s=6d71dd51&x-expires=1824366813&x-signature=valid_sig_456
"#;

    let a0_content = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:20
#EXTINF:20.01,
https://p16-ad-site-sign-sg.tiktokcdn.com/chunk_audio_01.image?lk3s=6d71dd51&x-expires=1824366775&x-signature=audio_sig_789
"#;

    // Write cached playlist files directly to disk
    tokio::fs::write(playlist_dir.join("master.m3u8"), master_content).await.unwrap();
    tokio::fs::write(playlist_dir.join("v0.m3u8"), v0_content).await.unwrap();
    tokio::fs::write(playlist_dir.join("a0.m3u8"), a0_content).await.unwrap();

    // 1. GET /api/stream/:slug/master.m3u8
    let master_resp = client
        .get(format!("{}/api/stream/{}/master.m3u8", base_url, test_slug))
        .send()
        .await
        .unwrap();

    assert_eq!(master_resp.status(), StatusCode::OK);
    assert_eq!(
        master_resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "application/vnd.apple.mpegurl; charset=utf-8"
    );
    assert_eq!(
        master_resp
            .headers()
            .get("access-control-allow-origin")
            .unwrap()
            .to_str()
            .unwrap(),
        "*"
    );

    let master_body = master_resp.text().await.unwrap();
    assert!(master_body.contains("#EXTM3U"));
    assert!(master_body.contains(r#"URI="a0.m3u8""#));
    assert!(master_body.contains("v0.m3u8"));

    // 2. GET /api/stream/:slug/v0.m3u8 (Sub-variant video)
    let v0_resp = client
        .get(format!("{}/api/stream/{}/v0.m3u8", base_url, test_slug))
        .send()
        .await
        .unwrap();

    assert_eq!(v0_resp.status(), StatusCode::OK);
    let v0_body = v0_resp.text().await.unwrap();
    // Direct ByteDance CDN links MUST be preserved intact
    assert!(v0_body.contains("https://p16-ad-site-sign-sg.tiktokcdn.com/chunk_video_01.image?lk3s=6d71dd51&x-expires=1824366813&x-signature=valid_sig_123"));
    assert!(v0_body.contains("https://p19-ad-site-sign-sg.tiktokcdn.com/chunk_video_02.image?lk3s=6d71dd51&x-expires=1824366813&x-signature=valid_sig_456"));

    // 3. GET /api/stream/:slug/a0.m3u8 (Sub-variant audio)
    let a0_resp = client
        .get(format!("{}/api/stream/{}/a0.m3u8", base_url, test_slug))
        .send()
        .await
        .unwrap();

    assert_eq!(a0_resp.status(), StatusCode::OK);
    let a0_body = a0_resp.text().await.unwrap();
    assert!(a0_body.contains("https://p16-ad-site-sign-sg.tiktokcdn.com/chunk_audio_01.image?lk3s=6d71dd51&x-expires=1824366775&x-signature=audio_sig_789"));

    // 4. Test invalid slug / characters protection
    let bad_slug_resp = client
        .get(format!("{}/api/stream/bad!slug@chars/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_slug_resp.status(), StatusCode::BAD_REQUEST);

    let bad_file_resp = client
        .get(format!("{}/api/stream/{}/bad*file?.m3u8", base_url, test_slug))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_file_resp.status(), StatusCode::BAD_REQUEST);

    // 5. Test missing file
    let missing_resp = client
        .get(format!("{}/api/stream/{}/non_existent.m3u8", base_url, test_slug))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    // Clean up test directory
    let _ = tokio::fs::remove_dir_all(&playlist_dir).await;
}

#[tokio::test]
async fn test_admin_login_and_auth_middleware() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    // 1. Login with invalid password
    let bad_login = client
        .post(format!("{}/api/admin/login", base_url))
        .json(&serde_json::json!({
            "password": "wrong_password_123"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);
    let bad_val: serde_json::Value = bad_login.json().await.unwrap();
    assert_eq!(bad_val["success"], false);

    // 1b. Old aliases must be strictly rejected
    for old_pass in &["admin", "film4k2026", "film4k@admin2026"] {
        let old_login = client
            .post(format!("{}/api/admin/login", base_url))
            .json(&serde_json::json!({ "password": old_pass }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            old_login.status(),
            StatusCode::UNAUTHORIZED,
            "Old password alias '{}' must be rejected",
            old_pass
        );
    }

    // 2. Login with valid secret
    let good_login = client
        .post(format!("{}/api/admin/login", base_url))
        .json(&serde_json::json!({
            "password": "test-admin-secret-key-42"
        }))
        .send()
        .await
        .unwrap();

    assert_eq!(good_login.status(), StatusCode::OK);
    let good_val: serde_json::Value = good_login.json().await.unwrap();
    assert_eq!(good_val["success"], true);
    let token = good_val["token"].as_str().expect("Token should be present");
    assert!(token.starts_with("adm_"));

    // 3. GET /api/admin/stats without authentication -> 401 Unauthorized
    let unauth_stats = client
        .get(format!("{}/api/admin/stats", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_stats.status(), StatusCode::UNAUTHORIZED);

    // 4. GET /api/admin/stats with Bearer token -> 200 OK
    let auth_stats = client
        .get(format!("{}/api/admin/stats", base_url))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token))
        .send()
        .await
        .unwrap();

    assert_eq!(auth_stats.status(), StatusCode::OK);
    let stats_val: serde_json::Value = auth_stats.json().await.unwrap();
    assert_eq!(stats_val["success"], true);
    assert!(stats_val["total_movies"].as_i64().unwrap() >= 2);
    assert!(stats_val["total_series"].as_i64().unwrap() >= 1);
    assert_eq!(stats_val["catalog_rows"], stats_val["total_movies"]);
    assert!(stats_val["total_source_movies"].is_null());
    assert!(stats_val["remaining_movies"].is_null());
    assert!(stats_val["crawler_status"]["is_running"].is_boolean());
    assert!(stats_val["disk_usage"]["human_readable"].is_string());

    let admin_movies = client.get(format!("{}/api/admin/movies?limit=5", base_url))
        .bearer_auth(token).send().await.unwrap();
    assert_eq!(admin_movies.status(), StatusCode::OK);

    let unauth_logs = client.get(format!("{}/api/admin/logs", base_url)).send().await.unwrap();
    assert_eq!(unauth_logs.status(), StatusCode::UNAUTHORIZED);
    let write_log = client.post(format!("{}/api/admin/logs", base_url))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token))
        .json(&serde_json::json!({"level":"info","message":"contract test entry"})).send().await.unwrap();
    assert_eq!(write_log.status(), StatusCode::NO_CONTENT);
    let logs = client.get(format!("{}/api/admin/logs?limit=10", base_url))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token)).send().await.unwrap();
    assert_eq!(logs.status(), StatusCode::OK);
    let logs_json: serde_json::Value = logs.json().await.unwrap();
    assert_eq!(logs_json["logs"][0]["message"], "contract test entry");
    let export = client.get(format!("{}/api/admin/logs/export", base_url))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token)).send().await.unwrap();
    assert_eq!(export.status(), StatusCode::OK);
    assert!(export.text().await.unwrap().contains("contract test entry"));

    // 5. Test Server-Side Logout: Invalidate session
    let logout_resp = client
        .post(format!("{}/api/admin/logout", base_url))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token))
        .send()
        .await
        .unwrap();
    assert_eq!(logout_resp.status(), StatusCode::OK);

    // Subsequent request with the logged out token must be rejected (401 Unauthorized)
    let post_logout_stats = client
        .get(format!("{}/api/admin/stats", base_url))
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token))
        .send()
        .await
        .unwrap();
    assert_eq!(post_logout_stats.status(), StatusCode::UNAUTHORIZED);

    // Static raw passwords must not authenticate protected endpoints.
    let key_stats = client
        .get(format!("{}/api/admin/stats", base_url))
        .header("X-Admin-Key", "test-admin-secret-key-42")
        .send()
        .await
        .unwrap();
    assert_eq!(key_stats.status(), StatusCode::UNAUTHORIZED);

    // Old X-Admin-Key must fail
    let bad_key_stats = client
        .get(format!("{}/api/admin/stats", base_url))
        .header("X-Admin-Key", "film4k@admin2026")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_key_stats.status(), StatusCode::UNAUTHORIZED);

    let no_session = client.get(format!("{}/api/admin/movies?search=Interstellar", base_url)).send().await.unwrap();
    assert_eq!(no_session.status(), StatusCode::UNAUTHORIZED);
    let admin_token = login_admin(&client, &base_url).await;
    let movies = client.get(format!("{}/api/admin/movies?search=Interstellar&page=1&limit=5", base_url))
        .bearer_auth(admin_token).send().await.unwrap();
    assert_eq!(movies.status(), StatusCode::OK);
    let movie_data: serde_json::Value = movies.json().await.unwrap();
    assert_eq!(movie_data["total"], 1);
    assert_eq!(movie_data["movies"][0]["slug"], "interstellar");
}

#[tokio::test]
async fn test_admin_crawler_control_and_stop() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();
    let token = login_admin(&client, &base_url).await;

    // 0. Verify unauthenticated /api/crawler/trigger is removed
    let removed_route_resp = client
        .post(format!("{}/api/crawler/trigger", base_url))
        .send()
        .await
        .unwrap();
    assert_ne!(removed_route_resp.status(), StatusCode::OK);

    // 1. Unauthenticated trigger -> 401 Unauthorized
    let unauth = client
        .post(format!("{}/api/admin/crawler/trigger", base_url))
        .json(&serde_json::json!({ "mode": "latest" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // 2. Trigger crawler via X-Admin-Key
    let trigger_resp = client
        .post(format!("{}/api/admin/crawler/trigger", base_url))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "mode": "latest" }))
        .send()
        .await
        .unwrap();
    assert_eq!(trigger_resp.status(), StatusCode::OK);
    let trigger_val: serde_json::Value = trigger_resp.json().await.unwrap();
    assert_eq!(trigger_val["mode"], "latest");

    // 3. Stop crawler via X-Admin-Key
    let stop_resp = client
        .post(format!("{}/api/admin/crawler/stop", base_url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(stop_resp.status(), StatusCode::OK);
    let stop_val: serde_json::Value = stop_resp.json().await.unwrap();
    assert_eq!(stop_val["success"], true);

    // 4. Test frontend crawler start, update, warmup endpoints
    let start_resp = client
        .post(format!("{}/api/admin/crawler/start", base_url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(start_resp.status(), StatusCode::OK);
    let start_val: serde_json::Value = start_resp.json().await.unwrap();
    assert_eq!(start_val["mode"], "full");

    let _ = client
        .post(format!("{}/api/admin/crawler/stop", base_url))
        .bearer_auth(&token)
        .send()
        .await;

    let update_resp = client
        .post(format!("{}/api/admin/crawler/update", base_url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(update_resp.status(), StatusCode::OK);

    let _ = client
        .post(format!("{}/api/admin/crawler/stop", base_url))
        .bearer_auth(&token)
        .send()
        .await;

    let warmup_resp = client
        .post(format!("{}/api/admin/crawler/warmup", base_url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(warmup_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_admin_cache_clear() {
    let (base_url, _, cache_base) = spawn_test_server_isolated().await;
    let client = Client::new();
    let token = login_admin(&client, &base_url).await;

    // Directory traversal rejection
    let traversal_resp = client
        .post(format!("{}/api/admin/cache/clear", base_url))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "slug": "../traversal_attack" }))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal_resp.status(), StatusCode::BAD_REQUEST);

    // Prepare mock cache directory
    let cache_dir = cache_base.join("test-admin-clear");
    tokio::fs::create_dir_all(&cache_dir).await.unwrap();
    tokio::fs::write(cache_dir.join("master.m3u8"), "#EXTM3U\n").await.unwrap();
    assert!(cache_dir.exists());

    // 1. Clear specific slug cache
    let clear_slug_resp = client
        .post(format!("{}/api/admin/cache/clear", base_url))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "slug": "test-admin-clear" }))
        .send()
        .await
        .unwrap();

    assert_eq!(clear_slug_resp.status(), StatusCode::OK);
    let clear_slug_val: serde_json::Value = clear_slug_resp.json().await.unwrap();
    assert_eq!(clear_slug_val["success"], true);
    assert_eq!(clear_slug_val["cleared_slug"], "test-admin-clear");
    assert!(!cache_dir.exists());

    // 1b. Test clear via URL parameter /api/admin/cache/clear/:slug
    let path_cache_dir = cache_base.join("test-admin-path-clear");
    tokio::fs::create_dir_all(&path_cache_dir).await.unwrap();
    tokio::fs::write(path_cache_dir.join("master.m3u8"), "#EXTM3U\n").await.unwrap();
    assert!(path_cache_dir.exists());

    let clear_path_resp = client
        .post(format!("{}/api/admin/cache/clear/test-admin-path-clear", base_url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();

    assert_eq!(clear_path_resp.status(), StatusCode::OK);
    let clear_path_val: serde_json::Value = clear_path_resp.json().await.unwrap();
    assert_eq!(clear_path_val["success"], true);
    assert_eq!(clear_path_val["cleared_slug"], "test-admin-path-clear");
    assert!(!path_cache_dir.exists());

    // 2. Clear all cache
    let cache_all_dir = cache_base.join("all-test-clear");
    tokio::fs::create_dir_all(&cache_all_dir).await.unwrap();
    tokio::fs::write(cache_all_dir.join("v0.m3u8"), "#EXTINF\n").await.unwrap();

    let clear_all_resp = client
        .post(format!("{}/api/admin/cache/clear", base_url))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();

    assert_eq!(clear_all_resp.status(), StatusCode::OK);
    let clear_all_val: serde_json::Value = clear_all_resp.json().await.unwrap();
    assert_eq!(clear_all_val["success"], true);
    assert!(!cache_all_dir.exists());
    let _ = tokio::fs::remove_dir_all(&cache_base).await;
}

#[tokio::test]
async fn test_api_home_endpoint() {
    let (base_url, db) = spawn_test_server().await;
    let client = Client::new();

    // 1. Initial GET /api/home (before external fetch, generates fallback from DB)
    let resp = client
        .get(format!("{}/api/home", base_url))
        .send()
        .await
        .expect("Failed to call /api/home");

    assert_eq!(resp.status(), StatusCode::OK);
    let home: HomeResponse = resp.json().await.expect("Failed to parse HomeResponse JSON");

    assert!(!home.hero.is_empty());
    assert!(!home.top.is_empty());
    assert!(!home.new_series.is_empty());
    assert!(!home.new_movies.is_empty());
    assert!(!home.list.is_empty());
    assert!(!home.genres.is_empty());
    assert!(home.total > 0);
    assert_eq!(home.page, 1);

    // 2. Validate exact JSON keys returned by the API
    let raw_val: serde_json::Value = client
        .get(format!("{}/api/home", base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let obj = raw_val.as_object().expect("Home response should be JSON object");
    assert!(obj.contains_key("hero"));
    assert!(obj.contains_key("top"));
    assert!(obj.contains_key("newSeries"));
    assert!(obj.contains_key("newMovies"));
    assert!(obj.contains_key("list"));
    assert!(obj.contains_key("genres"));
    assert!(obj.contains_key("total"));
    assert!(obj.contains_key("more"));
    assert!(obj.contains_key("page"));

    // 3. Test caching snapshot and immediate response
    let mut custom_home = home.clone();
    custom_home.total = 9999;
    db.save_home_cache(&custom_home).expect("Save home cache");

    let cached_resp: HomeResponse = client
        .get(format!("{}/api/home", base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // Should return the cached total
    assert_eq!(cached_resp.total, 9999);
}

#[tokio::test]
async fn test_api_search_suggest() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    // 1. Search for "inter" -> should match interstellar
    let resp = client
        .get(format!("{}/api/search/suggest?q=inter", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let data: SearchSuggestResponse = resp.json().await.unwrap();
    assert!(!data.results.is_empty());
    assert_eq!(data.results[0].slug, "interstellar");
    assert_eq!(data.results[0].title_vi.as_deref(), Some("Hố Đen Tử Thần"));

    // 2. Search for Vietnamese title "Hố Đen"
    let resp_vi = client
        .get(format!("{}/api/search/suggest?q=Hố", base_url))
        .send()
        .await
        .unwrap();

    let data_vi: SearchSuggestResponse = resp_vi.json().await.unwrap();
    assert!(!data_vi.results.is_empty());
    assert!(data_vi.results.iter().any(|r| r.slug == "interstellar"));

    // 3. Search for nonexistent query
    let resp_none = client
        .get(format!("{}/api/search/suggest?q=xyznonexistent", base_url))
        .send()
        .await
        .unwrap();

    let data_none: SearchSuggestResponse = resp_none.json().await.unwrap();
    assert!(data_none.results.is_empty());

    // 4. Empty query returns empty results
    let resp_empty = client
        .get(format!("{}/api/search/suggest?q=", base_url))
        .send()
        .await
        .unwrap();

    let data_empty: SearchSuggestResponse = resp_empty.json().await.unwrap();
    assert!(data_empty.results.is_empty());
}

#[tokio::test]
async fn test_api_movies_multi_criteria_filtering() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    // 1. Filter by country=US
    let resp = client
        .get(format!("{}/api/movies?country=US", base_url))
        .send()
        .await
        .unwrap();
    let data: MoviesResponse = resp.json().await.unwrap();
    assert!(!data.movies.is_empty());

    // 2. Filter by exact year=2014 (Interstellar)
    let resp_2014 = client
        .get(format!("{}/api/movies?year=2014", base_url))
        .send()
        .await
        .unwrap();
    let data_2014: MoviesResponse = resp_2014.json().await.unwrap();
    assert_eq!(data_2014.movies.len(), 1);
    assert_eq!(data_2014.movies[0].slug, "interstellar");

    // 3. Filter by year=<2012 (Interstellar 2014, Inception 2010, Breaking Bad 2008, Oppenheimer 2023)
    let resp_lt2012 = client
        .get(format!("{}/api/movies?year=<2012", base_url))
        .send()
        .await
        .unwrap();
    let data_lt2012: MoviesResponse = resp_lt2012.json().await.unwrap();
    assert_eq!(data_lt2012.movies.len(), 2); // inception (2010) & breaking-bad (2008)

    // 4. Filter by year range: 2009-2015
    let resp_range = client
        .get(format!("{}/api/movies?year=2009-2015", base_url))
        .send()
        .await
        .unwrap();
    let data_range: MoviesResponse = resp_range.json().await.unwrap();
    assert_eq!(data_range.movies.len(), 2); // inception (2010) & interstellar (2014)

    // 5. Filter by quality=4K
    let resp_4k = client
        .get(format!("{}/api/movies?quality=4K", base_url))
        .send()
        .await
        .unwrap();
    let data_4k: MoviesResponse = resp_4k.json().await.unwrap();
    assert!(!data_4k.movies.is_empty());

    // 6. Sort by score
    let resp_sort_score = client
        .get(format!("{}/api/movies?sort=score", base_url))
        .send()
        .await
        .unwrap();
    let data_score: MoviesResponse = resp_sort_score.json().await.unwrap();
    assert_eq!(data_score.movies[0].slug, "breaking-bad"); // score 9.5 is highest

    // 7. Sort by year
    let resp_sort_year = client
        .get(format!("{}/api/movies?sort=year", base_url))
        .send()
        .await
        .unwrap();
    let data_year: MoviesResponse = resp_sort_year.json().await.unwrap();
    assert_eq!(data_year.movies[0].slug, "oppenheimer"); // 2023 is newest

    // 8. Track filter: pd (phụ đề)
    let resp_pd = client
        .get(format!("{}/api/movies?track=pd", base_url))
        .send()
        .await
        .unwrap();
    let data_pd: MoviesResponse = resp_pd.json().await.unwrap();
    assert!(!data_pd.movies.is_empty());
}

#[tokio::test]
async fn test_api_movies_localized_genre_and_catalog_slugs() {
    let (base_url, db) = spawn_test_server().await;
    let mut movie = db.get_movie_by_slug("breaking-bad").unwrap().unwrap();
    movie.slug = "han-quoc-action-series".to_string();
    movie.title_vi = Some("Phim Hành Động Hàn Quốc".to_string());
    movie.genres = vec!["Hành Động".to_string()];
    movie.country = Some("Hàn Quốc".to_string());
    movie.movie_type = "tv".to_string();
    db.upsert_movie(&movie).unwrap();

    let client = Client::new();
    let response = client.get(format!("{}/api/movies?genre=hanh-dong&country=han-quoc&category=phim-bo", base_url))
        .send().await.unwrap();
    let data: MoviesResponse = response.json().await.unwrap();
    assert_eq!(data.total, 1);
    assert_eq!(data.movies[0].slug, "han-quoc-action-series");

    let single = client.get(format!("{}/api/movies?category=phim-le", base_url)).send().await.unwrap();
    let singles: MoviesResponse = single.json().await.unwrap();
    assert!(singles.movies.iter().all(|item| item.movie_type == "movie"));
}

#[tokio::test]
async fn test_api_movie_recommendations() {
    let (base_url, _) = spawn_test_server().await;
    let client = Client::new();

    let resp = client
        .get(format!("{}/api/movies/interstellar/recommendations", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let data: RecommendationsResponse = resp.json().await.unwrap();

    // Recommendations should not include interstellar itself
    assert!(!data.recommendations.is_empty());
    assert!(!data.recommendations.iter().any(|m| m.slug == "interstellar"));
    assert!(data.recommendations.len() <= 12);
}

#[tokio::test]
async fn test_hls_prewarming_service() {
    let temp_dir = std::env::temp_dir().join(format!("test_hls_prewarm_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let playlist_cache = webproxy_backend::PlaylistCacheService::new(&temp_dir);
    let db = Database::new_in_memory().unwrap();

    // Empty slugs should not fail
    playlist_cache.prewarm_hot_movies(&[], &db).await;

    // Clean up
    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

#[tokio::test]
async fn test_api_movies_by_slugs() {
    let (base_url, db) = spawn_test_server().await;
    let client = Client::new();

    // Seed "spider-man-brand-new-day" and "hope" as specified in task requirements
    let movie1 = Movie {
        id: None,
        slug: "spider-man-brand-new-day".to_string(),
        movie_type: "movie".to_string(),
        title_vi: Some("Người Nhện: Khởi Đầu Mới".to_string()),
        title_en: Some("Spider-Man: Brand New Day".to_string()),
        year: Some(2026),
        quality: Some("4K UHD".to_string()),
        score: Some(8.9),
        genres: vec!["Action".to_string(), "Adventure".to_string()],
        country: Some("US".to_string()),
        poster: Some("https://example.com/spiderman.jpg".to_string()),
        backdrop: Some("https://example.com/spiderman_bg.jpg".to_string()),
        overview: Some("Spider-Man embarks on a new chapter...".to_string()),
        total_episodes: Some(1),
        stream: None,
        episodes: vec![],
        servers: vec![],
        subtitles: vec![],
        audio_tracks: vec![],
    };

    let movie2 = Movie {
        id: None,
        slug: "hope".to_string(),
        movie_type: "movie".to_string(),
        title_vi: Some("Hy Vọng".to_string()),
        title_en: Some("Hope".to_string()),
        year: Some(2025),
        quality: Some("1080p".to_string()),
        score: Some(8.5),
        genres: vec!["Drama".to_string()],
        country: Some("KR".to_string()),
        poster: Some("https://example.com/hope.jpg".to_string()),
        backdrop: Some("https://example.com/hope_bg.jpg".to_string()),
        overview: Some("A touching drama of endurance and hope...".to_string()),
        total_episodes: Some(1),
        stream: None,
        episodes: vec![],
        servers: vec![],
        subtitles: vec![],
        audio_tracks: vec![],
    };

    db.upsert_movie(&movie1).expect("Failed to upsert movie1");
    db.upsert_movie(&movie2).expect("Failed to upsert movie2");

    // 1. GET /api/movies/by-slugs?slugs=spider-man-brand-new-day,hope -> 200 OK, returns 2 movies in input order
    let resp = client
        .get(format!("{}/api/movies/by-slugs?slugs=spider-man-brand-new-day,hope", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    let data: BySlugsResponse = resp.json().await.unwrap();
    assert_eq!(data.movies.len(), 2);
    assert_eq!(data.movies[0].slug, "spider-man-brand-new-day");
    assert_eq!(data.movies[0].title_en, Some("Spider-Man: Brand New Day".to_string()));
    assert_eq!(data.movies[1].slug, "hope");
    assert_eq!(data.movies[1].title_en, Some("Hope".to_string()));

    // 2. Strict order preservation: test reverse order slugs=hope,spider-man-brand-new-day
    let resp_rev = client
        .get(format!("{}/api/movies/by-slugs?slugs=hope,spider-man-brand-new-day", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp_rev.status(), StatusCode::OK);
    let data_rev: BySlugsResponse = resp_rev.json().await.unwrap();
    assert_eq!(data_rev.movies.len(), 2);
    assert_eq!(data_rev.movies[0].slug, "hope");
    assert_eq!(data_rev.movies[1].slug, "spider-man-brand-new-day");

    // 3. Nonexistent slugs return empty array with status 200
    let resp_nonexistent = client
        .get(format!("{}/api/movies/by-slugs?slugs=nonexistent-slug-1,nonexistent-slug-2", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp_nonexistent.status(), StatusCode::OK);
    let data_nonexistent: BySlugsResponse = resp_nonexistent.json().await.unwrap();
    assert!(data_nonexistent.movies.is_empty());

    // 4. Empty or missing slugs returns empty array with status 200
    let resp_empty = client
        .get(format!("{}/api/movies/by-slugs", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp_empty.status(), StatusCode::OK);
    let data_empty: BySlugsResponse = resp_empty.json().await.unwrap();
    assert!(data_empty.movies.is_empty());

    let resp_empty_param = client
        .get(format!("{}/api/movies/by-slugs?slugs=", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp_empty_param.status(), StatusCode::OK);
    let data_empty_param: BySlugsResponse = resp_empty_param.json().await.unwrap();
    assert!(data_empty_param.movies.is_empty());

    // 5. Mixed existing and nonexistent slugs
    let resp_mixed = client
        .get(format!("{}/api/movies/by-slugs?slugs=ghost,hope,fake-slug", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp_mixed.status(), StatusCode::OK);
    let data_mixed: BySlugsResponse = resp_mixed.json().await.unwrap();
    assert_eq!(data_mixed.movies.len(), 1);
    assert_eq!(data_mixed.movies[0].slug, "hope");
}

#[tokio::test]
async fn test_api_stream_episode_routing_and_validation() {
    let (base_url, _db, cache_base) = spawn_test_server_isolated().await;
    let client = Client::new();

    // 1. Invalid episode <= 0 returns 400 Bad Request
    let resp_zero = client
        .get(format!("{}/api/stream/breaking-bad/ep/0/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_zero.status(), StatusCode::BAD_REQUEST);

    let resp_neg = client
        .get(format!("{}/api/stream/breaking-bad/ep/-1/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_neg.status(), StatusCode::BAD_REQUEST);

    // 2. Unsafe slug returns 400 Bad Request
    let resp_unsafe = client
        .get(format!("{}/api/stream/..%2fsecret/ep/2/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_unsafe.status(), StatusCode::BAD_REQUEST);

    let resp_unsafe_file = client
        .get(format!("{}/api/stream/breaking-bad/ep/2/..%2fsecret.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_unsafe_file.status(), StatusCode::BAD_REQUEST);

    // 3. Cache simulation for episode 2:
    let ep2_dir = cache_base.join("breaking-bad_ep2");
    tokio::fs::create_dir_all(&ep2_dir).await.unwrap();
    let sample_master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2000000\nv0.m3u8\n";
    let sample_sub = "#EXTM3U\n#EXTINF:10.0,\nhttps://cdn.example.com/ep2_chunk01.ts\n";
    tokio::fs::write(ep2_dir.join("master.m3u8"), sample_master).await.unwrap();
    tokio::fs::write(ep2_dir.join("v0.m3u8"), sample_sub).await.unwrap();

    // 4. Request episode 2 master.m3u8
    let resp_ep2 = client
        .get(format!("{}/api/stream/breaking-bad/ep/2/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_ep2.status(), StatusCode::OK);
    let body_ep2 = resp_ep2.text().await.unwrap();
    assert!(body_ep2.contains("v0.m3u8"));

    // 5. Request episode 2 subplaylist file v0.m3u8
    let resp_sub = client
        .get(format!("{}/api/stream/breaking-bad/ep/2/v0.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_sub.status(), StatusCode::OK);
    let body_sub = resp_sub.text().await.unwrap();
    assert!(body_sub.contains("ep2_chunk01.ts"));

    // Clean up test cache
    let _ = tokio::fs::remove_dir_all(&ep2_dir).await;
}

#[tokio::test]
async fn test_api_stream_episode_nonexistent_never_plays_episode_one() {
    let (base_url, _db) = spawn_test_server().await;
    let client = Client::new();

    // Episode 99 does not exist for breaking-bad (only eps 1 and 2 exist in seed data)
    let resp = client
        .get(format!("{}/api/stream/breaking-bad/ep/99/master.m3u8", base_url))
        .send()
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let body = resp.text().await.unwrap();
    assert!(body.contains("Episode 99 for slug 'breaking-bad' is not available"));
    // Ensure episode 1 URL is NOT returned
    assert!(!body.contains("bb_s1e1.m3u8"));
}

#[tokio::test]
async fn test_api_proxy_stream_rejects_ip_literals_and_fails_closed_dns() {
    let (base_url, _db) = spawn_test_server().await;
    let client = Client::new();

    // 1. Reject public IPv4 literals
    let resp_ip1 = client
        .get(format!("{}/api/proxy/stream?url=http://1.1.1.1/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_ip1.status(), StatusCode::FORBIDDEN);
    let text1 = resp_ip1.text().await.unwrap();
    assert!(text1.contains("Access to IP literal is not permitted by proxy policy"));

    let resp_ip2 = client
        .get(format!("{}/api/proxy/stream?url=http://8.8.8.8/chunk.ts", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_ip2.status(), StatusCode::FORBIDDEN);

    // 2. Reject IPv6 literals
    let resp_ipv6 = client
        .get(format!("{}/api/proxy/stream?url=http://[2606:4700:4700::1111]/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_ipv6.status(), StatusCode::FORBIDDEN);

    // 3. Reject loopback and internal IPs
    let resp_local = client
        .get(format!("{}/api/proxy/stream?url=http://127.0.0.1:8090/status", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_local.status(), StatusCode::FORBIDDEN);

    // 4. DNS failure (or RFC 2544 sinkhole fake-IP) on non-existent domain fails closed
    let resp_dns = client
        .get(format!("{}/api/proxy/stream?url=https://unresolvable-domain-xyz.film4k.net/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_dns.status(), StatusCode::FORBIDDEN);
    let text_dns = resp_dns.text().await.unwrap();
    assert!(
        text_dns.contains("Failed to resolve host via DNS")
            || text_dns.contains("Access to internal host is denied"),
        "Expected fail-closed DNS or internal IP rejection, got: {}",
        text_dns
    );
}

#[tokio::test]
async fn test_api_stream_sub_endpoint_and_caching() {
    let (base_url, _db, cache_base) = spawn_test_server_isolated().await;
    let client = Client::new();

    let movie_sub_dir = cache_base.join("sub-test-movie/sub");
    tokio::fs::create_dir_all(&movie_sub_dir).await.unwrap();
    let movie_vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nBreaking Bad Movie Sub\n";
    tokio::fs::write(movie_sub_dir.join("vietnamese.vtt"), movie_vtt)
        .await
        .unwrap();

    let ep2_sub_dir = cache_base.join("sub-test-movie_ep2/sub");
    tokio::fs::create_dir_all(&ep2_sub_dir).await.unwrap();
    let ep2_vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nBreaking Bad Ep 2 Sub\n";
    tokio::fs::write(ep2_sub_dir.join("vietnamese_ep2.vtt"), ep2_vtt)
        .await
        .unwrap();

    // 1. Movie subtitle via /api/stream/:slug/sub/:file
    let resp_sub = client
        .get(format!("{}/api/stream/sub-test-movie/sub/vietnamese.vtt", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_sub.status(), StatusCode::OK);
    assert_eq!(
        resp_sub.headers().get("content-type").unwrap().to_str().unwrap(),
        "text/vtt; charset=utf-8"
    );
    assert_eq!(
        resp_sub.headers().get("access-control-allow-origin").unwrap().to_str().unwrap(),
        "*"
    );
    let body_sub = resp_sub.text().await.unwrap();
    assert!(body_sub.contains("Breaking Bad Movie Sub"));

    // 2. Movie subtitle via root /stream/:slug/sub/:file
    let resp_root_sub = client
        .get(format!("{}/stream/sub-test-movie/sub/vietnamese.vtt", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_root_sub.status(), StatusCode::OK);
    assert_eq!(
        resp_root_sub.headers().get("content-type").unwrap().to_str().unwrap(),
        "text/vtt; charset=utf-8"
    );
    assert_eq!(
        resp_root_sub.headers().get("access-control-allow-origin").unwrap().to_str().unwrap(),
        "*"
    );

    // 3. Episode 2 subtitle via /api/stream/:slug/ep/:ep/sub/:file
    let resp_ep2 = client
        .get(format!("{}/api/stream/sub-test-movie/ep/2/sub/vietnamese_ep2.vtt", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_ep2.status(), StatusCode::OK);
    assert_eq!(
        resp_ep2.headers().get("content-type").unwrap().to_str().unwrap(),
        "text/vtt; charset=utf-8"
    );
    assert_eq!(
        resp_ep2.headers().get("access-control-allow-origin").unwrap().to_str().unwrap(),
        "*"
    );
    let body_ep2 = resp_ep2.text().await.unwrap();
    assert!(body_ep2.contains("Breaking Bad Ep 2 Sub"));

    // 4. Episode 2 subtitle via root /stream/:slug/ep/:ep/sub/:file
    let resp_root_ep2 = client
        .get(format!("{}/stream/sub-test-movie/ep/2/sub/vietnamese_ep2.vtt", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_root_ep2.status(), StatusCode::OK);
    assert_eq!(
        resp_root_ep2.headers().get("content-type").unwrap().to_str().unwrap(),
        "text/vtt; charset=utf-8"
    );

    // 5. Unsafe filename validation
    let resp_unsafe = client
        .get(format!("{}/api/stream/sub-test-movie/sub/..%2Fetc%2Fpasswd", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_unsafe.status(), StatusCode::BAD_REQUEST);

    // 6. Invalid episode validation (ep <= 0)
    let resp_invalid_ep0 = client
        .get(format!("{}/api/stream/sub-test-movie/ep/0/sub/vietnamese.vtt", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_invalid_ep0.status(), StatusCode::BAD_REQUEST);

    // Clean up
    let _ = tokio::fs::remove_dir_all(&cache_base).await;
}

#[tokio::test]
async fn test_multi_season_friends_stream_endpoints() {
    let (base_url, db, base_playlists_dir) = spawn_test_server_isolated().await;
    let client = Client::new();

    // 1. Seed friends with Season 1 and Season 2 episodes in SQLite
    let mut episodes = Vec::new();
    // Season 1: 24 episodes
    for ep in 1..=24 {
        episodes.push(Episode {
            id: None,
            movie_slug: "friends".to_string(),
            season: 1,
            episode: ep,
            title: if ep == 5 { Some("Bột giặt Đông Đức".to_string()) } else { Some(format!("Tập {}", ep)) },
            runtime: Some(22),
            still: None,
            sources: vec![Source {
                label: "Server 1".to_string(),
                hls_url: format!("https://film4k.net/api/hls/friends_s1e{}.m3u8", ep),
                proxy_stream_url: None,
            }],
            servers: vec![],
            subtitles: vec![],
            audio_tracks: vec![],
        });
    }
    // Season 2: 24 episodes (S2E1 is globalIndex 25, S2E5 is globalIndex 29)
    for ep in 1..=24 {
        episodes.push(Episode {
            id: None,
            movie_slug: "friends".to_string(),
            season: 2,
            episode: ep,
            title: match ep {
                1 => Some("Bạn gái mới của Ross".to_string()),
                5 => Some("Năm miếng thịt nướng và một quả cà tím".to_string()),
                _ => Some(format!("Tập {}", ep)),
            },
            runtime: Some(22),
            still: None,
            sources: vec![Source {
                label: "Server 1".to_string(),
                hls_url: format!("https://film4k.net/api/hls/friends_s2e{}.m3u8", ep),
                proxy_stream_url: None,
            }],
            servers: vec![],
            subtitles: vec![],
            audio_tracks: vec![],
        });
    }

    let friends_movie = Movie {
        id: None,
        slug: "friends".to_string(),
        movie_type: "tv".to_string(),
        title_vi: Some("Những Người Bạn".to_string()),
        title_en: Some("Friends".to_string()),
        year: Some(1994),
        quality: Some("1080p".to_string()),
        score: Some(8.9),
        genres: vec!["Comedy".to_string(), "Romance".to_string()],
        country: Some("US".to_string()),
        poster: None,
        backdrop: None,
        overview: Some("The lives, loves, and laughs of six friends in Manhattan.".to_string()),
        total_episodes: Some(48),
        stream: None,
        episodes,
        servers: vec![],
        subtitles: vec![],
        audio_tracks: vec![],
    };
    db.upsert_movie(&friends_movie).expect("Failed to upsert friends movie");

    // 2. Pre-populate mock cache for S1E5, S2E1 (ep 25, season 2), and S2E5 (ep 29, season 2)
    let s1e5_dir = base_playlists_dir.join("friends_ep5");
    let s2e1_dir = base_playlists_dir.join("friends_s2_ep25");
    let s2e5_dir = base_playlists_dir.join("friends_s2_ep29");

    tokio::fs::create_dir_all(&s1e5_dir).await.unwrap();
    tokio::fs::create_dir_all(&s2e1_dir).await.unwrap();
    tokio::fs::create_dir_all(&s2e5_dir).await.unwrap();

    let s1e5_master = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-STREAM-INF:BANDWIDTH=3000000\nv0.m3u8\n";
    let s2e1_master = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-STREAM-INF:BANDWIDTH=3000000\nv0.m3u8?season=2\n";
    let s2e5_master = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-STREAM-INF:BANDWIDTH=3000000\nv0.m3u8?season=2\n";

    tokio::fs::write(s1e5_dir.join("master.m3u8"), s1e5_master).await.unwrap();
    tokio::fs::write(s2e1_dir.join("master.m3u8"), s2e1_master).await.unwrap();
    tokio::fs::write(s2e5_dir.join("master.m3u8"), s2e5_master).await.unwrap();

    let s2e1_v0 = "#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10.0,\nhttps://cdn.example.com/s2e1_chunk.ts\n";
    tokio::fs::write(s2e1_dir.join("v0.m3u8"), s2e1_v0).await.unwrap();

    let s2e1_sub_dir = s2e1_dir.join("sub");
    tokio::fs::create_dir_all(&s2e1_sub_dir).await.unwrap();
    let s2e1_vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nS2E1 Ross's New Girlfriend Sub\n";
    tokio::fs::write(s2e1_sub_dir.join("vietnamese.vtt"), s2e1_vtt).await.unwrap();

    // 3. Test GET /api/movies/friends to verify all 48 episodes exist
    let movie_resp = client
        .get(format!("{}/api/movies/friends", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(movie_resp.status(), StatusCode::OK);
    let movie_json: serde_json::Value = movie_resp.json().await.unwrap();
    let ep_list = movie_json["episodes"].as_array().unwrap();
    assert_eq!(ep_list.len(), 48);
    // S1E5 (index 4)
    assert_eq!(ep_list[4]["season"], 1);
    assert_eq!(ep_list[4]["episode"], 5);
    assert_eq!(ep_list[4]["title"], "Bột giặt Đông Đức");
    // S2E1 (index 24)
    assert_eq!(ep_list[24]["season"], 2);
    assert_eq!(ep_list[24]["episode"], 1);
    assert_eq!(ep_list[24]["title"], "Bạn gái mới của Ross");
    // S2E5 (index 28)
    assert_eq!(ep_list[28]["season"], 2);
    assert_eq!(ep_list[28]["episode"], 5);
    assert_eq!(ep_list[28]["title"], "Năm miếng thịt nướng và một quả cà tím");

    // 4. Test S1E5 stream: /api/stream/friends/ep/5/master.m3u8
    let resp_s1e5 = client
        .get(format!("{}/api/stream/friends/ep/5/master.m3u8", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_s1e5.status(), StatusCode::OK);
    let body_s1e5 = resp_s1e5.text().await.unwrap();
    assert_eq!(body_s1e5, s1e5_master);

    // 5. Test S2E1 stream: /api/stream/friends/ep/25/master.m3u8?season=2
    let resp_s2e1 = client
        .get(format!("{}/api/stream/friends/ep/25/master.m3u8?season=2", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_s2e1.status(), StatusCode::OK);
    let body_s2e1 = resp_s2e1.text().await.unwrap();
    assert_eq!(body_s2e1, s2e1_master);

    // 6. Test S2E5 stream: /api/stream/friends/ep/29/master.m3u8?season=2
    let resp_s2e5 = client
        .get(format!("{}/api/stream/friends/ep/29/master.m3u8?season=2", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_s2e5.status(), StatusCode::OK);
    let body_s2e5 = resp_s2e5.text().await.unwrap();
    assert_eq!(body_s2e5, s2e5_master);

    // 7. Test S2E1 sub-playlist: /api/stream/friends/ep/25/v0.m3u8?season=2
    let resp_v0 = client
        .get(format!("{}/api/stream/friends/ep/25/v0.m3u8?season=2", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_v0.status(), StatusCode::OK);
    let body_v0 = resp_v0.text().await.unwrap();
    assert_eq!(body_v0, s2e1_v0);

    // 8. Test S2E1 subtitle: /api/stream/friends/ep/25/sub/vietnamese.vtt?season=2
    let resp_s2e1_sub = client
        .get(format!("{}/api/stream/friends/ep/25/sub/vietnamese.vtt?season=2", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_s2e1_sub.status(), StatusCode::OK);
    let body_sub = resp_s2e1_sub.text().await.unwrap();
    assert!(body_sub.contains("Ross's New Girlfriend Sub"));

    // Clean up
    let _ = tokio::fs::remove_dir_all(&base_playlists_dir).await;
}

#[tokio::test]
async fn test_admin_cookie_auth_crud_and_shared_contracts() {
    let (base_url, db, cache_base) = spawn_test_server_isolated().await;
    let client = Client::new();

    // 1. Login returns HttpOnly SameSite=Strict session cookie AND Bearer token
    let login_resp = client
        .post(format!("{}/api/admin/login", base_url))
        .json(&serde_json::json!({ "password": "test-admin-secret-key-42" }))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let set_cookie = login_resp
        .headers()
        .get(reqwest::header::SET_COOKIE)
        .expect("Set-Cookie header should be present")
        .to_str()
        .unwrap()
        .to_string();
    assert!(set_cookie.contains("bofilm_admin_session=adm_"));
    assert!(set_cookie.contains("HttpOnly"));
    assert!(set_cookie.contains("SameSite=Strict"));
    assert!(set_cookie.contains("Path=/api/admin"));
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

    // 2. Authenticate to /api/admin/stats using ONLY the session Cookie (no Authorization header)
    let stats_via_cookie = client
        .get(format!("{}/api/admin/stats", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .unwrap();
    assert_eq!(stats_via_cookie.status(), StatusCode::OK);

    // 3. Public /api/crawler/status omits recent_logs and current_slug
    let pub_status: serde_json::Value = client
        .get(format!("{}/api/crawler/status", base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        pub_status
            .get("recent_logs")
            .and_then(|v| v.as_array())
            .is_none_or(|a| a.is_empty())
    );
    assert!(pub_status["current_slug"].is_null());

    // 4. Unknown crawler mode returns 400 Bad Request
    let bad_mode = client
        .post(format!("{}/api/admin/crawler/trigger", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .json(&serde_json::json!({ "mode": "stage1_catalog" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_mode.status(), StatusCode::BAD_REQUEST);
    let bad_mode_json: serde_json::Value = bad_mode.json().await.unwrap();
    assert_eq!(bad_mode_json["success"], false);
    assert_eq!(bad_mode_json["error"], "Unsupported crawler mode");

    // 5. GET /api/admin/movies includes has_cached_m3u8 + supports q & sort=name_asc
    let cached_interstellar = cache_base.join("interstellar");
    tokio::fs::create_dir_all(&cached_interstellar).await.unwrap();
    tokio::fs::write(cached_interstellar.join("master.m3u8"), "#EXTM3U\n")
        .await
        .unwrap();

    let sorted_resp: serde_json::Value = client
        .get(format!("{}/api/admin/movies?sort=name_asc&limit=20", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let items = sorted_resp["movies"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    // "Biến Chất" < "Hố Đen Tử Thần" < "Kẻ Đánh Cắp Giấc Mơ" < "Oppenheimer"
    assert_eq!(items[0]["slug"], "breaking-bad");
    assert_eq!(items[0]["has_cached_m3u8"], false);
    let interstellar_item = items.iter().find(|m| m["slug"] == "interstellar").unwrap();
    assert_eq!(interstellar_item["has_cached_m3u8"], true);

    let q_resp: serde_json::Value = client
        .get(format!("{}/api/admin/movies?q=Oppenheimer", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(q_resp["total"], 1);
    assert_eq!(q_resp["movies"][0]["slug"], "oppenheimer");

    // 6. Admin Movie CRUD: POST create, invalid slug rejection, PUT update, DELETE purge
    let bad_slug_create = client
        .post(format!("{}/api/admin/movies", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .json(&serde_json::json!({
            "slug": "Invalid_Slug!",
            "title_vi": "Phim Lỗi"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_slug_create.status(), StatusCode::BAD_REQUEST);

    let create_resp = client
        .post(format!("{}/api/admin/movies", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .json(&serde_json::json!({
            "slug": "dune-part-two",
            "title_vi": "Hành Tinh Cát: Phần Hai",
            "title_en": "Dune: Part Two",
            "movie_type": "movie",
            "year": 2024,
            "quality": "4K",
            "score": 8.8,
            "country": "Mỹ",
            "genres": ["Khoa Học Viễn Tưởng", "Phiêu Lưu"],
            "poster": "https://image.tmdb.org/t/p/w500/dune2.jpg",
            "backdrop": "https://image.tmdb.org/t/p/w1280/dune2_bg.jpg",
            "overview": "Paul Atreides unites with Chani and the Fremen.",
            "total_episodes": 1,
            "stream": "https://secret.dangducminh.io.vn/?url=https%3A%2F%2Ffiml4k.fun%2Fapi%2Fhls%2FDUNE2_TOKEN%2Fmaster.m3u8"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::OK);
    let create_json: serde_json::Value = create_resp.json().await.unwrap();
    assert_eq!(create_json["success"], true);
    assert_eq!(create_json["slug"], "dune-part-two");

    // Verify legacy wrapper was unwrapped when stored/fetched
    let fetched_dune = db.get_movie_by_slug("dune-part-two").unwrap().unwrap();
    assert_eq!(
        fetched_dune.stream,
        Some(serde_json::Value::String(
            "https://fiml4k.fun/api/hls/DUNE2_TOKEN/master.m3u8".to_string()
        ))
    );

    // PUT metadata edit with empty stream preserves existing stream
    let update_resp = client
        .put(format!("{}/api/admin/movies/dune-part-two", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .json(&serde_json::json!({
            "slug": "dune-part-two",
            "title_vi": "Hành Tinh Cát 2 (IMAX)",
            "title_en": "Dune: Part Two",
            "movie_type": "movie",
            "year": 2024,
            "quality": "4K IMAX",
            "score": 9.0,
            "country": "Mỹ",
            "genres": ["Khoa Học Viễn Tưởng"],
            "poster": "https://image.tmdb.org/t/p/w500/dune2.jpg",
            "backdrop": "https://image.tmdb.org/t/p/w1280/dune2_bg.jpg",
            "overview": "Updated overview",
            "total_episodes": 1,
            "stream": ""
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_resp.status(), StatusCode::OK);
    let updated_dune = db.get_movie_by_slug("dune-part-two").unwrap().unwrap();
    assert_eq!(updated_dune.title_vi.as_deref(), Some("Hành Tinh Cát 2 (IMAX)"));
    assert_eq!(
        updated_dune.stream,
        Some(serde_json::Value::String(
            "https://fiml4k.fun/api/hls/DUNE2_TOKEN/master.m3u8".to_string()
        ))
    );

    // Seed playlist cache dir for dune-part-two and verify DELETE purges both DB row and cache dir
    let dune_cache = cache_base.join("dune-part-two");
    tokio::fs::create_dir_all(&dune_cache).await.unwrap();
    tokio::fs::write(dune_cache.join("master.m3u8"), "#EXTM3U\n")
        .await
        .unwrap();

    let del_resp = client
        .delete(format!("{}/api/admin/movies/dune-part-two", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);
    let del_json: serde_json::Value = del_resp.json().await.unwrap();
    assert_eq!(del_json["success"], true);
    assert_eq!(del_json["deleted"], "dune-part-two");
    assert!(db.get_movie_by_slug("dune-part-two").unwrap().is_none());
    assert!(!dune_cache.exists());

    // 7. Query-param episode route /api/stream/:slug/master.m3u8?ep=2 preserves ?ep=2 on child playlists
    let bb_ep2_dir = cache_base.join("breaking-bad_ep2");
    tokio::fs::create_dir_all(&bb_ep2_dir).await.unwrap();
    tokio::fs::write(
        bb_ep2_dir.join("master.m3u8"),
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"EN\",URI=\"a0.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=3000000\nv0.m3u8\n",
    )
    .await
    .unwrap();
    let master_ep2_q = client
        .get(format!("{}/api/stream/breaking-bad/master.m3u8?ep=2", base_url))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(master_ep2_q.contains("URI=\"a0.m3u8?ep=2\""));
    assert!(master_ep2_q.contains("\nv0.m3u8?ep=2"));

    // 8. Logout invalidates cookie session
    let logout = client
        .post(format!("{}/api/admin/logout", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::OK);
    let after_logout = client
        .get(format!("{}/api/admin/stats", base_url))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .unwrap();
    assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);

    let _ = tokio::fs::remove_dir_all(&cache_base).await;
}

#[tokio::test]
async fn test_perf_compression_caching_etag_server_timing_and_ram_invalidation() {
    let (base_url, _db, cache_base) = spawn_test_server_isolated().await;
    let client = Client::new();
    let token = login_admin(&client, &base_url).await;

    // 1. /api/home: Cache-Control, weak ETag, Server-Timing, 304 Not Modified, and gzip/br compression
    let raw_home = client
        .get(format!("{}/api/home", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(raw_home.status(), StatusCode::OK);
    assert_eq!(
        raw_home
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("public, max-age=30, stale-while-revalidate=120")
    );
    let home_etag = raw_home
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("ETag should be present on /api/home")
        .to_string();
    assert!(home_etag.starts_with("W/\""));
    assert!(
        raw_home
            .headers()
            .get("server-timing")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("cache;desc=")),
        "Server-Timing header should be present on /api/home"
    );
    let raw_home_bytes = raw_home.bytes().await.unwrap();

    let not_mod = client
        .get(format!("{}/api/home", base_url))
        .header("if-none-match", &home_etag)
        .send()
        .await
        .unwrap();
    assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);

    let gzip_home = client
        .get(format!("{}/api/home", base_url))
        .header("accept-encoding", "gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(gzip_home.status(), StatusCode::OK);
    assert_eq!(
        gzip_home
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("gzip")
    );
    let gzip_home_bytes = gzip_home.bytes().await.unwrap();
    assert!(
        gzip_home_bytes.len() < raw_home_bytes.len(),
        "Gzip home ({} B) should be smaller than uncompressed ({} B)",
        gzip_home_bytes.len(),
        raw_home_bytes.len()
    );

    let br_home = client
        .get(format!("{}/api/home", base_url))
        .header("accept-encoding", "br")
        .send()
        .await
        .unwrap();
    assert_eq!(br_home.status(), StatusCode::OK);
    assert_eq!(
        br_home
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("br")
    );

    // 2. /api/movies/:slug: Cache-Control, ETag, Server-Timing, 304
    let movie_resp = client
        .get(format!("{}/api/movies/interstellar", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(movie_resp.status(), StatusCode::OK);
    assert_eq!(
        movie_resp
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("public, max-age=30, stale-while-revalidate=120")
    );
    assert!(movie_resp
        .headers()
        .get("server-timing")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("db;desc=\"sqlite_movie\"")));
    let movie_etag = movie_resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    let movie_304 = client
        .get(format!("{}/api/movies/interstellar", base_url))
        .header("if-none-match", &movie_etag)
        .send()
        .await
        .unwrap();
    assert_eq!(movie_304.status(), StatusCode::NOT_MODIFIED);

    // 3. /api/admin/* must NEVER be cached (no-store, private)
    let admin_stats = client
        .get(format!("{}/api/admin/stats", base_url))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(admin_stats.status(), StatusCode::OK);
    assert_eq!(
        admin_stats
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store, private")
    );

    // 4. /api/stream/*: RAM cache hit + pre-warming + Server-Timing + gzip + admin cache clear invalidation
    let slug = "perf-stream-movie";
    let dir = cache_base.join(slug);
    tokio::fs::create_dir_all(&dir).await.unwrap();
    let master = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",DEFAULT=YES,URI=\"a0.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=1920x1080\nv0.m3u8\n";
    let mut v0 = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:10\n");
    for i in 0..20 {
        v0.push_str(&format!(
            "#EXTINF:10.0,\nhttps://p16-ad-site-sign-sg.tiktokcdn.com/seg_{:03}.image?x-expires=1899999999&x-signature=sig_{:03}\n",
            i, i
        ));
    }
    let a0 = "#EXTM3U\n#EXT-X-VERSION:7\n#EXTINF:10.0,\nhttps://p16-ad-site-sign-sg.tiktokcdn.com/aud_001.image\n";
    tokio::fs::write(dir.join("master.m3u8"), master).await.unwrap();
    tokio::fs::write(dir.join("v0.m3u8"), &v0).await.unwrap();
    tokio::fs::write(dir.join("a0.m3u8"), a0).await.unwrap();

    // First request warms RAM from disk
    let m1 = client
        .get(format!("{}/api/stream/{}/master.m3u8", base_url, slug))
        .send()
        .await
        .unwrap();
    assert_eq!(m1.status(), StatusCode::OK);
    assert!(m1
        .headers()
        .get("server-timing")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("disk_hit")));

    // Second request hits RAM cache directly
    let m2 = client
        .get(format!("{}/api/stream/{}/master.m3u8", base_url, slug))
        .send()
        .await
        .unwrap();
    assert_eq!(m2.status(), StatusCode::OK);
    assert!(m2
        .headers()
        .get("server-timing")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("ram_hit")));

    // Sub-playlist v0.m3u8 should compress with gzip and be served from warm RAM
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    let v0_resp = client
        .get(format!("{}/api/stream/{}/v0.m3u8", base_url, slug))
        .header("accept-encoding", "gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(v0_resp.status(), StatusCode::OK);
    assert_eq!(
        v0_resp
            .headers()
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("gzip")
    );
    assert!(v0_resp
        .headers()
        .get("server-timing")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("ram_hit")));

    // Global admin cache clear must invalidate RAM cache as well as disk
    let clear_resp = client
        .post(format!("{}/api/admin/cache/clear", base_url))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(clear_resp.status(), StatusCode::OK);

    let after_clear = client
        .get(format!("{}/api/stream/{}/v0.m3u8", base_url, slug))
        .send()
        .await
        .unwrap();
    assert_eq!(after_clear.status(), StatusCode::NOT_FOUND);

    // 3b. /api/filters returns 200 OK + Cache-Control + Server-Timing + ETag
    let filters_resp = client
        .get(format!("{}/api/filters", base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(filters_resp.status(), StatusCode::OK);
    assert_eq!(
        filters_resp
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("public, max-age=30, stale-while-revalidate=120")
    );
    assert!(filters_resp.headers().get("server-timing").is_some());
    assert!(filters_resp.headers().get("etag").is_some());

    let _ = tokio::fs::remove_dir_all(&cache_base).await;
}
