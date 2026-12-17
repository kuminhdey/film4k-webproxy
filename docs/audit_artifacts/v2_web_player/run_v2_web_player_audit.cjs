// /Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/run_v2_web_player_audit.cjs
// Round 2 Live Playwright Real-User Behavior Audit + Page/Video Performance Benchmark Runner
// Supports: --phase baseline (Phase A) or --phase after (Phase B)

const fs = require('fs');
const path = require('path');
const http = require('http');
const crypto = require('crypto');
const { spawn, execSync } = require('child_process');

const PW_PATHS = [
  '/Users/kuminhdey/Downloads/Minh_Test/node_modules/playwright',
  '/Users/kuminhdey/Downloads/bot_pharamcity/node_modules/playwright',
  '/Users/kuminhdey/.npm/_npx/e41f203b7505f1fb/node_modules/playwright',
  'playwright',
];
let playwright = null;
for (const p of PW_PATHS) {
  try {
    playwright = require(p);
    break;
  } catch (_) {}
}
if (!playwright) {
  throw new Error('Playwright module not found');
}

const args = process.argv.slice(2);
const phaseIdx = args.indexOf('--phase');
const PHASE = phaseIdx >= 0 && args[phaseIdx + 1] ? args[phaseIdx + 1] : 'baseline';
const PHASE_TAG = PHASE === 'after' ? 'phaseB' : 'phaseA';

const REPO_ROOT = '/Users/kuminhdey/Downloads/webproxy';
const ARTIFACT_DIR = path.join(REPO_ROOT, 'docs/audit_artifacts/v2_web_player');
const BRAIN_DIR = '/Users/kuminhdey/.gemini/antigravity/brain/88b173d8-3b05-414a-8144-73ba37d4d3ca';
const PORT = Number(process.env.AUDIT_PORT || 18101);
const BASE_URL = `http://127.0.0.1:${PORT}`;
const TEMP_DB = `/tmp/audit_v2_web_${PORT}.db`;
const TEMP_PLAYLISTS = `/tmp/audit_v2_playlists_${PORT}`;
const TEMP_CWD = `/tmp/audit_v2_cwd_${PORT}`;
const TEMP_HLS = `/tmp/audit_v2_hls_${PORT}`;
const CHROME_PATH = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';

fs.mkdirSync(ARTIFACT_DIR, { recursive: true });
fs.mkdirSync(BRAIN_DIR, { recursive: true });
fs.mkdirSync(TEMP_PLAYLISTS, { recursive: true });
fs.mkdirSync(TEMP_CWD, { recursive: true });
fs.mkdirSync(TEMP_HLS, { recursive: true });

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

function sha256File(filePath) {
  if (!fs.existsSync(filePath)) return null;
  return crypto.createHash('sha256').update(fs.readFileSync(filePath)).digest('hex');
}

function findBackendBinary() {
  const candidates = [
    path.join(REPO_ROOT, 'target/release/webproxy_backend'),
    path.join(REPO_ROOT, 'target/debug/webproxy_backend'),
  ];
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  throw new Error('webproxy_backend binary not found in target/release or target/debug');
}

async function saveShot(page, name, fullPage = false) {
  const fileName = `${PHASE_TAG}_${name}.png`;
  const brainPath = path.join(BRAIN_DIR, fileName);
  const repoPath = path.join(ARTIFACT_DIR, fileName);
  await page.screenshot({ path: brainPath, fullPage });
  fs.copyFileSync(brainPath, repoPath);
  return { fileName, brainPath, repoPath };
}

async function waitForHealth(url, timeoutMs = 25000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const ok = await new Promise((resolve) => {
      const req = http.get(url, { timeout: 1500 }, (res) => {
        res.resume();
        resolve(res.statusCode === 200);
      });
      req.on('error', () => resolve(false));
      req.on('timeout', () => {
        req.destroy();
        resolve(false);
      });
    });
    if (ok) return true;
    await wait(250);
  }
  return false;
}

// Generate deterministic real multi-variant HLS fixture (1080p + 720p + HLS WebVTT subtitle track)
function generateLocalHlsFixture(hlsDir) {
  fs.mkdirSync(path.join(hlsDir, 'v1080'), { recursive: true });
  fs.mkdirSync(path.join(hlsDir, 'v720'), { recursive: true });
  fs.mkdirSync(path.join(hlsDir, 'subs'), { recursive: true });

  // 20-second streams so seek/scrub/continue-watching (>6s, <duration-15 => wait: 36s so >6s and <duration-15!)
  // Make 36-second streams with 2s segments using fast ultrafast preset so ffmpeg finishes in ~1.5s!
  execSync(
    `ffmpeg -y -f lavfi -i testsrc=size=1280x720:rate=24 -f lavfi -i sine=frequency=440:sample_rate=44100 ` +
      `-t 36 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 24 -sc_threshold 0 -c:a aac -b:a 96k ` +
      `-f hls -hls_time 2 -hls_playlist_type vod -hls_segment_filename "${path.join(hlsDir, 'v1080/seg_%03d.ts')}" "${path.join(hlsDir, 'v1080/prog.m3u8')}"`,
    { stdio: 'ignore' }
  );
  execSync(
    `ffmpeg -y -f lavfi -i testsrc=size=640x360:rate=24 -f lavfi -i sine=frequency=660:sample_rate=44100 ` +
      `-t 36 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 24 -sc_threshold 0 -c:a aac -b:a 64k ` +
      `-f hls -hls_time 2 -hls_playlist_type vod -hls_segment_filename "${path.join(hlsDir, 'v720/seg_%03d.ts')}" "${path.join(hlsDir, 'v720/prog.m3u8')}"`,
    { stdio: 'ignore' }
  );

  const vttContent = [
    'WEBVTT',
    '',
    '00:00:00.000 --> 00:00:12.000',
    'Phụ đề HLS Tiếng Việt đang hoạt động chuẩn xác.',
    '',
    '00:00:12.000 --> 00:00:36.000',
    'Dòng phụ đề thứ hai kiểm thử thời gian thực.',
    '',
  ].join('\n');
  fs.writeFileSync(path.join(hlsDir, 'subs/vi.vtt'), vttContent);

  const subM3u8 = [
    '#EXTM3U',
    '#EXT-X-VERSION:3',
    '#EXT-X-TARGETDURATION:36',
    '#EXT-X-MEDIA-SEQUENCE:0',
    '#EXT-X-PLAYLIST-TYPE:VOD',
    '#EXTINF:36.0,',
    'vi.vtt',
    '#EXT-X-ENDLIST',
    '',
  ].join('\n');
  fs.writeFileSync(path.join(hlsDir, 'subs/vi.m3u8'), subM3u8);

  const masterM3u8 = [
    '#EXTM3U',
    '#EXT-X-VERSION:3',
    '#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="Tiếng Việt",LANGUAGE="vi",DEFAULT=NO,AUTOSELECT=YES,URI="subs/vi.m3u8"',
    '#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1920x1080,NAME="1080p",SUBTITLES="subs"',
    'v1080/prog.m3u8',
    '#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,NAME="720p",SUBTITLES="subs"',
    'v720/prog.m3u8',
    '',
  ].join('\n');
  fs.writeFileSync(path.join(hlsDir, 'master.m3u8'), masterM3u8);

  // Separate custom VTT file for user upload test
  const customVttPath = path.join(hlsDir, 'custom_upload_vi.vtt');
  fs.writeFileSync(
    customVttPath,
    [
      'WEBVTT',
      '',
      '00:00:00.000 --> 00:00:18.000',
      'Phụ đề tùy chỉnh tải lên thành công!',
      '',
      '00:00:18.000 --> 00:00:36.000',
      'Kiểm thử độ trễ và màu sắc phụ đề tùy chỉnh.',
      '',
    ].join('\n')
  );
  return { masterPath: path.join(hlsDir, 'master.m3u8'), customVttPath };
}

function startLocalHlsServer(hlsDir) {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      res.setHeader('Access-Control-Allow-Origin', '*');
      res.setHeader('Access-Control-Allow-Methods', 'GET, OPTIONS');
      if (req.method === 'OPTIONS') {
        res.writeHead(204);
        res.end();
        return;
      }
      const cleanUrl = (req.url || '/').split('?')[0];
      if (cleanUrl === '/fail403/master.m3u8') {
        res.writeHead(403, { 'Content-Type': 'text/plain' });
        res.end('Forbidden upstream simulation');
        return;
      }
      const rel = cleanUrl.replace(/^\/+/, '');
      const fullPath = path.join(hlsDir, rel);
      if (!fullPath.startsWith(hlsDir) || !fs.existsSync(fullPath) || fs.statSync(fullPath).isDirectory()) {
        res.writeHead(404);
        res.end('Not Found');
        return;
      }
      const ext = path.extname(fullPath).toLowerCase();
      const ct =
        ext === '.m3u8'
          ? 'application/vnd.apple.mpegurl'
          : ext === '.ts'
          ? 'video/mp2t'
          : ext === '.vtt'
          ? 'text/vtt; charset=utf-8'
          : 'application/octet-stream';
      res.writeHead(200, { 'Content-Type': ct, 'Cache-Control': 'no-cache' });
      fs.createReadStream(fullPath).pipe(res);
    });
    server.listen(0, '127.0.0.1', () => {
      resolve({ server, port: server.address().port });
    });
  });
}

// Seed deterministic multi-server + 5-episode fixture movie into ISOLATED temp DB only!
function seedFixtureMovieInTempDb(dbPath) {
  const serversJson = JSON.stringify([
    { id: 'sv1', label: 'Vietsub #1 (VIP)', name: 'Vietsub #1 (VIP)', hlsUrl: '/api/stream/audit-local-hls-fixture/master.m3u8', quality: '1080p' },
    { id: 'sv2', label: 'Vietsub #2 (Dự phòng)', name: 'Vietsub #2 (Dự phòng)', hlsUrl: '/api/stream/audit-local-hls-fixture/master.m3u8?server=1', quality: '1080p' },
  ]);
  const epInserts = [1, 2, 3, 4, 5].map((ep) => {
    const epSrv = JSON.stringify([
      { id: `ep-${ep}-sv1`, label: 'Vietsub #1 (VIP)', hlsUrl: ep === 1 ? '/api/stream/audit-local-hls-fixture/master.m3u8' : `/api/stream/audit-local-hls-fixture/ep/${ep}/master.m3u8`, quality: '1080p' },
      { id: `ep-${ep}-sv2`, label: 'Vietsub #2 (Dự phòng)', hlsUrl: ep === 1 ? '/api/stream/audit-local-hls-fixture/master.m3u8?server=1' : `/api/stream/audit-local-hls-fixture/ep/${ep}/master.m3u8?server=1`, quality: '1080p' },
    ]).replace(/'/g, "''");
    return `INSERT OR REPLACE INTO episodes (movie_slug, season, episode, title, runtime, sources_json, servers_json) VALUES ('audit-local-hls-fixture', 1, ${ep}, 'Tập ${ep}', 45, '${epSrv}', '${epSrv}');`;
  }).join('\n');
  const sql = `
    INSERT OR REPLACE INTO movies (
      slug, movie_type, title_vi, title_en, search_text, year, quality, score,
      genres_json, country, poster, backdrop, overview, total_episodes, stream, servers_json
    ) VALUES (
      'audit-local-hls-fixture',
      'tv',
      'Phim Kiểm Thử Trình Phát HLS',
      'Audit Local HLS Fixture',
      'phim kiem thu trinh phat hls audit local hls fixture',
      2026,
      '4K',
      9.2,
      '["Phim Hành Động","Phim Khoa Học Viễn Tưởng"]',
      'Mỹ',
      '/logo.png',
      '/logo.png',
      'Bộ phim kiểm thử đa máy chủ và đa độ phân giải 1080p/720p kèm phụ đề WebVTT cho bài đánh giá tự động.',
      5,
      '/api/stream/audit-local-hls-fixture/master.m3u8',
      '${serversJson.replace(/'/g, "''")}'
    );
    ${epInserts}
  `;
  execSync(`sqlite3 "${dbPath}"`, { input: sql });
}

const PERF_INIT_SCRIPT = `
  window.__perf = { fcp: null, lcp: null, cls: 0, lcpElement: null };
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (e.name === 'first-contentful-paint' && window.__perf.fcp === null) {
          window.__perf.fcp = Math.round(e.startTime);
        }
      }
    }).observe({ type: 'paint', buffered: true });
  } catch (_) {}
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        window.__perf.lcp = Math.round(e.startTime);
        window.__perf.lcpElement = e.element ? e.element.tagName + '.' + (e.element.className || '').toString().slice(0, 40) : null;
      }
    }).observe({ type: 'largest-contentful-paint', buffered: true });
  } catch (_) {}
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (!e.hadRecentInput) window.__perf.cls += e.value;
      }
    }).observe({ type: 'layout-shift', buffered: true });
  } catch (_) {}
`;

// Measure Page Load metrics in a fresh cold browser context
async function measurePageLoad(browser, url, viewport, waitExtraMs = 1200) {
  const ctx = await browser.newContext({ viewport, locale: 'vi-VN' });
  await ctx.addInitScript(PERF_INIT_SCRIPT);
  const page = await ctx.newPage();
  const cdp = await ctx.newCDPSession(page);
  await cdp.send('Network.enable');

  let totalTransferBytes = 0;
  let requestCount = 0;
  let jsBytes = 0;
  let cssBytes = 0;
  let imgBytes = 0;
  let apiBytes = 0;
  const encodings = new Set();
  const localEncodings = new Set();
  const assetCacheControls = new Set();
  const serverTimings = [];
  const reqMap = new Map();

  cdp.on('Network.responseReceived', (ev) => {
    const h = ev.response.headers || {};
    const ce = h['content-encoding'] || h['Content-Encoding'];
    const cc = h['cache-control'] || h['Cache-Control'];
    if (ce) encodings.add(ce);
    if (ev.response.url.startsWith(BASE_URL)) {
      if (ce) localEncodings.add(ce);
      if (ev.response.url.includes('/assets/') && cc) assetCacheControls.add(cc);
    }
    const st = h['server-timing'] || h['Server-Timing'];
    if (st) serverTimings.push({ url: ev.response.url.replace(BASE_URL, ''), st });
    reqMap.set(ev.requestId, {
      type: ev.type,
      url: ev.response.url,
      mime: ev.response.mimeType,
    });
  });

  cdp.on('Network.loadingFinished', (ev) => {
    requestCount++;
    const len = ev.encodedDataLength || 0;
    totalTransferBytes += len;
    const meta = reqMap.get(ev.requestId);
    if (meta) {
      if (meta.type === 'Script' || meta.url.endsWith('.js')) jsBytes += len;
      else if (meta.type === 'Stylesheet' || meta.url.endsWith('.css')) cssBytes += len;
      else if (meta.type === 'Image') imgBytes += len;
      else if (meta.url.includes('/api/')) apiBytes += len;
    }
  });

  let navCount = 0;
  page.on('framenavigated', (frame) => {
    if (frame === page.mainFrame()) navCount += 1;
  });

  const navStart = Date.now();
  const isWatch = url.includes('/xem-phim/');
  await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 12000 }).catch(() => {});
  if (isWatch) {
    await page.locator('video, [role="alert"]').first().waitFor({ timeout: 3500 }).catch(() => {});
  } else {
    await page.locator('main h1, main h2').first().waitFor({ timeout: 4000 }).catch(() => {});
  }
  await wait(waitExtraMs);
  const wallLoadMs = Date.now() - navStart;

  let navMetrics = { ttfbMs: null, dclMs: null, loadEventMs: null, fcpMs: null, lcpMs: null, lcpElement: null, cls: 0 };
  for (let attempt = 0; attempt < 4; attempt++) {
    try {
      await page.waitForLoadState('domcontentloaded', { timeout: 5000 }).catch(() => {});
      navMetrics = await page.evaluate(() => {
        const nav = performance.getEntriesByType('navigation')[0];
        return {
          ttfbMs: nav ? Math.round(nav.responseStart - nav.requestStart) : null,
          dclMs: nav ? Math.round(nav.domContentLoadedEventEnd - nav.startTime) : null,
          loadEventMs: nav ? Math.round(nav.loadEventEnd - nav.startTime) : null,
          fcpMs: window.__perf?.fcp ?? null,
          lcpMs: window.__perf?.lcp ?? null,
          lcpElement: window.__perf?.lcpElement ?? null,
          cls: Number((window.__perf?.cls || 0).toFixed(4)),
        };
      });
      break;
    } catch (_) {
      await wait(600);
    }
  }

  await ctx.close();
  return {
    url: url.replace(BASE_URL, ''),
    viewport: `${viewport.width}x${viewport.height}`,
    ...navMetrics,
    swMidLoadReloads: Math.max(0, navCount - 1),
    wallLoadMs,
    requestCount,
    totalTransferBytes,
    totalTransferKiB: Number((totalTransferBytes / 1024).toFixed(1)),
    jsKiB: Number((jsBytes / 1024).toFixed(1)),
    cssKiB: Number((cssBytes / 1024).toFixed(1)),
    imgKiB: Number((imgBytes / 1024).toFixed(1)),
    apiKiB: Number((apiBytes / 1024).toFixed(1)),
    contentEncodings: Array.from(encodings),
    localContentEncodings: Array.from(localEncodings),
    assetCacheControls: Array.from(assetCacheControls),
    serverTimings: serverTimings.slice(0, 12),
  };
}

// Measure Video Time-To-First-Frame (TTFF) on Watch page
async function measureVideoTTFF(browser, watchPath, label, viewport = { width: 1440, height: 900 }, maxWaitMs = 20000, customRouteFn = null) {
  const ctx = await browser.newContext({ viewport, locale: 'vi-VN' });
  await ctx.addInitScript(PERF_INIT_SCRIPT);
  const page = await ctx.newPage();
  if (customRouteFn) {
    await customRouteFn(page);
  }

  const streamHeaders = [];
  let masterReqStart = null;
  let masterStatus = null;
  let masterMs = null;

  page.on('request', (req) => {
    if (req.url().includes('/master.m3u8') && masterReqStart === null) {
      masterReqStart = Date.now();
    }
  });
  page.on('response', (res) => {
    const u = res.url();
    if (u.includes('/api/stream/') || u.includes('.m3u8')) {
      const h = res.headers();
      if (u.includes('/master.m3u8') && masterStatus === null) {
        masterStatus = res.status();
        masterMs = masterReqStart ? Date.now() - masterReqStart : null;
      }
      streamHeaders.push({
        url: u.replace(BASE_URL, '').slice(0, 140),
        status: res.status(),
        xCache: h['x-cache'] || null,
        serverTiming: h['server-timing'] || null,
        contentEncoding: h['content-encoding'] || null,
      });
    }
  });

  const navStart = Date.now();
  await page.goto(`${BASE_URL}${watchPath}`, { waitUntil: 'domcontentloaded', timeout: 30000 });

  let readyState2Ms = null;
  let firstFrameMs = null;
  let finalVideo = null;
  let fatalSeenAt = null;
  let midLoadReloads = 0;

  while (Date.now() - navStart < maxWaitMs) {
    let state = null;
    try {
      state = await page.evaluate(() => {
        const v = document.querySelector('video');
        const alertText = document.querySelector('[role="alert"]')?.innerText?.trim() || null;
        if (!v) return { noVideo: true, alertText };
        if (v.paused) {
          v.muted = true;
          v.play().catch(() => {});
        }
        return {
          readyState: v.readyState,
          networkState: v.networkState,
          paused: v.paused,
          currentTime: v.currentTime,
          duration: v.duration,
          videoWidth: v.videoWidth,
          videoHeight: v.videoHeight,
          alertText,
          error: v.error ? { code: v.error.code, message: v.error.message } : null,
        };
      });
    } catch (_) {
      // Capture baseline SW controllerchange mid-load reload instead of aborting
      midLoadReloads += 1;
      await wait(250);
      continue;
    }

    const elapsed = Date.now() - navStart;
    if (state) {
      finalVideo = state;
      if (!state.noVideo) {
        if (readyState2Ms === null && state.readyState >= 2) {
          readyState2Ms = elapsed;
        }
        if (firstFrameMs === null && state.readyState >= 2 && state.currentTime > 0) {
          firstFrameMs = elapsed;
        }
        if (readyState2Ms !== null && firstFrameMs !== null && state.currentTime > 1.0) {
          break;
        }
      }
      if (state.alertText && state.alertText.includes('Không thể phát video')) {
        if (fatalSeenAt === null) fatalSeenAt = elapsed;
        else if (elapsed - fatalSeenAt > 1200) break;
      }
    }
    await wait(150);
  }

  let shot = null;
  if (label) {
    shot = await saveShot(page, label, false);
  }

  await ctx.close();
  return {
    watchPath,
    readyState2Ms,
    firstFrameMs,
    midLoadReloads,
    masterStatus,
    masterMs,
    passed: readyState2Ms !== null && firstFrameMs !== null && (finalVideo?.videoWidth || 0) > 0,
    video: finalVideo,
    streamHeaders: streamHeaders.slice(0, 12),
    shot: shot ? shot.brainPath : null,
  };
}

// Comprehensive Taste Skill 2.5 + UI/UX Pro Max DOM/Contrast/Touch/Overflow evaluator
async function runUiUxDiagnostics(page, viewportLabel) {
  return await page.evaluate((vpLabel) => {
    function parseRgb(str) {
      if (!str) return null;
      const m = str.match(/rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)(?:\s*,\s*([\d.]+))?\s*\)/i);
      if (!m) return null;
      return { r: parseFloat(m[1]), g: parseFloat(m[2]), b: parseFloat(m[3]), a: m[4] !== undefined ? parseFloat(m[4]) : 1 };
    }
    function blend(fg, bg) {
      const a = fg.a + bg.a * (1 - fg.a);
      if (a === 0) return { r: 0, g: 0, b: 0, a: 0 };
      return {
        r: (fg.r * fg.a + bg.r * bg.a * (1 - fg.a)) / a,
        g: (fg.g * fg.a + bg.g * bg.a * (1 - fg.a)) / a,
        b: (fg.b * fg.a + bg.b * bg.a * (1 - fg.a)) / a,
        a,
      };
    }
    function getEffectiveBg(el) {
      const layers = [];
      let cur = el;
      while (cur && cur.nodeType === 1) {
        const bg = parseRgb(getComputedStyle(cur).backgroundColor);
        if (bg && bg.a > 0) layers.push(bg);
        if (bg && bg.a >= 0.99) break;
        cur = cur.parentElement;
      }
      let acc = { r: 6, g: 11, b: 5, a: 1 };
      for (let i = layers.length - 1; i >= 0; i--) acc = blend(layers[i], acc);
      return acc;
    }
    function relLum({ r, g, b }) {
      const conv = (v) => {
        const s = v / 255;
        return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
      };
      return 0.2126 * conv(r) + 0.7152 * conv(g) + 0.0722 * conv(b);
    }
    function contrastRatio(c1, c2) {
      const l1 = relLum(c1);
      const l2 = relLum(c2);
      return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
    }
    function isVisible(el) {
      const st = getComputedStyle(el);
      if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) < 0.05) return false;
      const r = el.getBoundingClientRect();
      return r.width > 1 && r.height > 1;
    }

    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const overflowX = document.documentElement.scrollWidth - vw;

    // Headings order check
    const headings = Array.from(document.querySelectorAll('h1,h2,h3,h4,h5,h6')).filter(isVisible).map((h) => ({
      tag: h.tagName.toLowerCase(),
      level: parseInt(h.tagName[1], 10),
      text: (h.innerText || '').trim().slice(0, 60),
      fontSize: parseFloat(getComputedStyle(h).fontSize),
    }));
    const headingSkips = [];
    for (let i = 1; i < headings.length; i++) {
      if (headings[i].level > headings[i - 1].level + 1) {
        headingSkips.push(`${headings[i - 1].tag}->${headings[i].tag} ("${headings[i].text}")`);
      }
    }

    // Touch targets & unlabeled controls
    const interactives = Array.from(document.querySelectorAll('a,button,input,select,textarea,[role="button"],[role="slider"]')).filter(isVisible);
    const under44 = [];
    const under24 = [];
    const unlabeled = [];
    for (const el of interactives) {
      const r = el.getBoundingClientRect();
      const text = (el.innerText || el.value || '').trim();
      const name = text || el.getAttribute('aria-label') || el.getAttribute('title') || el.getAttribute('placeholder') || '';
      if (!name) {
        unlabeled.push({ tag: el.tagName, cls: (el.className || '').toString().slice(0, 60) });
      }
      if (r.width < 24 || r.height < 24) {
        under24.push({ tag: el.tagName, name: name.slice(0, 40), w: Math.round(r.width), h: Math.round(r.height) });
      } else if (r.width < 44 || r.height < 44) {
        under44.push({ tag: el.tagName, name: name.slice(0, 40), w: Math.round(r.width), h: Math.round(r.height) });
      }
    }

    // Contrast & banned purple/violet check
    const contrastFailures = [];
    const purpleViolations = [];
    const tinyTextNodes = [];
    const allEls = Array.from(document.querySelectorAll('*')).filter(isVisible);
    for (const el of allEls) {
      const st = getComputedStyle(el);
      // Purple/violet detection in bg or color (r > 110, b > 130, g < min(r,b) - 35)
      for (const prop of ['color', 'backgroundColor', 'borderColor']) {
        const c = parseRgb(st[prop]);
        if (c && c.a > 0.15 && c.r > 100 && c.b > 130 && c.g < Math.min(c.r, c.b) - 35) {
          purpleViolations.push({ tag: el.tagName, prop, val: st[prop], text: (el.innerText || '').trim().slice(0, 30) });
        }
      }
      const directText = Array.from(el.childNodes)
        .filter((n) => n.nodeType === 3)
        .map((n) => (n.textContent || '').trim())
        .join('');
      if (directText.length >= 2) {
        const fs = parseFloat(st.fontSize);
        if (fs < 11) {
          tinyTextNodes.push({ tag: el.tagName, fs, text: directText.slice(0, 35) });
        }
        const fg = parseRgb(st.color);
        if (fg && fg.a > 0.1) {
          const bg = getEffectiveBg(el);
          const blendedFg = blend(fg, bg);
          const ratio = contrastRatio(blendedFg, bg);
          const fw = parseInt(st.fontWeight, 10) || 400;
          const isLarge = fs >= 18.66 || (fs >= 14 && fw >= 700);
          const threshold = isLarge ? 3.0 : 4.5;
          if (ratio < threshold) {
            contrastFailures.push({
              tag: el.tagName,
              text: directText.slice(0, 35),
              ratio: Number(ratio.toFixed(2)),
              threshold,
              fg: st.color,
              bg: `rgb(${Math.round(bg.r)},${Math.round(bg.g)},${Math.round(bg.b)})`,
            });
          }
        }
      }
    }

    // Broken images & missing alt/dims
    const imgs = Array.from(document.querySelectorAll('img')).filter(isVisible);
    const brokenImgs = imgs.filter((i) => i.complete && i.naturalWidth === 0).map((i) => i.src.slice(0, 100));
    const missingAlt = imgs.filter((i) => !i.hasAttribute('alt')).length;
    const missingDims = imgs.filter((i) => !i.getAttribute('width') && !i.getAttribute('height') && getComputedStyle(i).aspectRatio === 'auto').length;

    return {
      viewport: vpLabel,
      vw,
      vh,
      overflowX,
      h1Count: headings.filter((h) => h.level === 1).length,
      headingSkips,
      under24Count: under24.length,
      under24Sample: under24.slice(0, 10),
      under44Count: under44.length,
      under44Sample: under44.slice(0, 12),
      unlabeledCount: unlabeled.length,
      unlabeledSample: unlabeled.slice(0, 10),
      contrastFailCount: contrastFailures.length,
      contrastFailSample: contrastFailures.slice(0, 10),
      purpleViolationCount: purpleViolations.length,
      purpleSample: purpleViolations.slice(0, 5),
      tinyTextCount: tinyTextNodes.length,
      tinyTextSample: tinyTextNodes.slice(0, 8),
      brokenImgsCount: brokenImgs.length,
      brokenImgsSample: brokenImgs.slice(0, 5),
      missingAlt,
      missingDims,
      hasSkipLink: !!document.querySelector('a[href="#main-content"]'),
      landmarks: {
        header: document.querySelectorAll('header').length,
        nav: document.querySelectorAll('nav').length,
        main: document.querySelectorAll('main').length,
        footer: document.querySelectorAll('footer').length,
      },
    };
  }, viewportLabel);
}

async function main() {
  const realMoviesDb = path.join(REPO_ROOT, 'movies.db');
  const realFilm4kDb = path.join(REPO_ROOT, 'film4k.db');
  const dbShaBefore = {
    moviesDb: sha256File(realMoviesDb),
    film4kDb: sha256File(realFilm4kDb),
  };

  let backendProc = null;
  let browser = null;
  let localHlsServer = null;

  const report = {
    phase: PHASE,
    runAt: new Date().toISOString(),
    port: PORT,
    gitHead: execSync('git rev-parse --short HEAD', { cwd: REPO_ROOT }).toString().trim(),
    dbShaBefore,
    benchmarks: {
      pageLoad: {},
      videoTTFF: {},
    },
    storefront: {},
    videoPlayer: {},
    diagnostics: {},
    screenshots: [],
    consoleErrors: [],
    pageErrors: [],
  };

  try {
    // Clean any stale temp paths
    for (const p of [TEMP_DB, `${TEMP_DB}-wal`, `${TEMP_DB}-shm`]) {
      if (fs.existsSync(p)) fs.unlinkSync(p);
    }
    fs.rmSync(TEMP_PLAYLISTS, { recursive: true, force: true });
    fs.mkdirSync(TEMP_PLAYLISTS, { recursive: true });
    fs.copyFileSync(realMoviesDb, TEMP_DB);
    seedFixtureMovieInTempDb(TEMP_DB);

    const { customVttPath } = generateLocalHlsFixture(TEMP_HLS);
    const hlsSrv = await startLocalHlsServer(TEMP_HLS);
    localHlsServer = hlsSrv.server;
    const hlsBaseUrl = `http://127.0.0.1:${hlsSrv.port}`;

    // Symlink frontend into TEMP_CWD for static resolution fallback
    const fgSymlink = path.join(TEMP_CWD, 'frontend');
    if (!fs.existsSync(fgSymlink)) {
      fs.symlinkSync(path.join(REPO_ROOT, 'frontend'), fgSymlink);
    }

    const binPath = findBackendBinary();
    report.backendBinary = binPath;

    backendProc = spawn(binPath, [], {
      cwd: TEMP_CWD,
      env: {
        ...process.env,
        HOST: '127.0.0.1',
        PORT: String(PORT),
        DATABASE_PATH: TEMP_DB,
        PLAYLISTS_DIR: TEMP_PLAYLISTS,
        STATIC_DIR: path.join(REPO_ROOT, 'frontend/dist'),
        ADMIN_PASSWORD: 'AuditWebPass2026!',
        RUST_LOG: 'info',
      },
      stdio: ['ignore', 'pipe', 'pipe'],
    });

    const backendLogs = [];
    backendProc.stdout.on('data', (d) => backendLogs.push(d.toString()));
    backendProc.stderr.on('data', (d) => backendLogs.push(d.toString()));

    const healthy = await waitForHealth(`${BASE_URL}/api/health`, 25000);
    if (!healthy) {
      throw new Error(`Isolated backend failed healthcheck on ${BASE_URL}:\n${backendLogs.join('').slice(-1200)}`);
    }
    await wait(2500);

    browser = await playwright.chromium.launch({
      headless: true,
      executablePath: fs.existsSync(CHROME_PATH) ? CHROME_PATH : undefined,
      args: ['--autoplay-policy=no-user-gesture-required'],
    });

    // =========================================================================
    // PART 1: REAL PAGE LOAD & VIDEO TTFF BENCHMARKS
    // =========================================================================
    const viewports = [
      { key: 'desktop', width: 1440, height: 900 },
      { key: 'tablet', width: 768, height: 1024 },
      { key: 'mobile', width: 390, height: 844 },
    ];
    const pagesToBench = [
      { key: 'home', path: '/' },
      { key: 'detail', path: '/phim/spider-man-brand-new-day' },
      { key: 'watch', path: '/xem-phim/spider-man-brand-new-day/full' },
    ];

    for (const vp of viewports) {
      report.benchmarks.pageLoad[vp.key] = {};
      for (const p of pagesToBench) {
        report.benchmarks.pageLoad[vp.key][p.key] = await measurePageLoad(
          browser,
          `${BASE_URL}${p.path}`,
          { width: vp.width, height: vp.height },
          p.key === 'watch' ? 800 : 1000
        );
      }
    }

    // Video TTFF: Cold stream (fresh cache dir) vs Warm cache hit on real upstream film & series Ep 2!
    // Clear playlists dir right before Cold measurement so it is guaranteed cold!
    fs.rmSync(TEMP_PLAYLISTS, { recursive: true, force: true });
    fs.mkdirSync(TEMP_PLAYLISTS, { recursive: true });

    console.error('[stage] 1b: Video TTFF benchmarks (upstream + local deterministic fixture)...');
    report.benchmarks.videoTTFF.spidermanCold = await measureVideoTTFF(
      browser,
      '/xem-phim/spider-man-brand-new-day/full',
      '05_desktop_watch_spiderman_cold',
      { width: 1440, height: 900 },
      14000
    );
    report.benchmarks.videoTTFF.spidermanWarm = await measureVideoTTFF(
      browser,
      '/xem-phim/spider-man-brand-new-day/full',
      null,
      { width: 1440, height: 900 },
      report.benchmarks.videoTTFF.spidermanCold.passed ? 14000 : 6000
    );
    report.benchmarks.videoTTFF.seriesEp2Cold = await measureVideoTTFF(
      browser,
      '/xem-phim/light-to-the-night/tap-2',
      '06_desktop_watch_series_ep2_real',
      { width: 1440, height: 900 },
      14000
    );
    report.benchmarks.videoTTFF.seriesEp2Warm = await measureVideoTTFF(
      browser,
      '/xem-phim/light-to-the-night/tap-2',
      null,
      { width: 1440, height: 900 },
      report.benchmarks.videoTTFF.seriesEp2Cold.passed ? 14000 : 6000
    );

    // Deterministic Local HLS Fixture Cold (first backend playlist disk hit + manifest) vs Warm (second hit) TTFF
    // Pre-seed playlist in TEMP_PLAYLISTS/audit-local-hls-fixture so REAL Rust backend serves master.m3u8 & prog.m3u8!
    const cachedFixtureDir = path.join(TEMP_PLAYLISTS, 'audit-local-hls-fixture');
    fs.mkdirSync(cachedFixtureDir, { recursive: true });
    // Rewrite local master/variant m3u8 so segments point to local HLS server directly while playlists come from real Rust backend!
    const v1080Prog = fs.readFileSync(path.join(TEMP_HLS, 'v1080/prog.m3u8'), 'utf8').replace(/(seg_\d+\.ts)/g, `${hlsBaseUrl}/v1080/$1`);
    const v720Prog = fs.readFileSync(path.join(TEMP_HLS, 'v720/prog.m3u8'), 'utf8').replace(/(seg_\d+\.ts)/g, `${hlsBaseUrl}/v720/$1`);
    const subProg = fs.readFileSync(path.join(TEMP_HLS, 'subs/vi.m3u8'), 'utf8').replace(/vi\.vtt/g, `${hlsBaseUrl}/subs/vi.vtt`);
    fs.writeFileSync(path.join(cachedFixtureDir, 'v0.m3u8'), v1080Prog);
    fs.writeFileSync(path.join(cachedFixtureDir, 'v1.m3u8'), v720Prog);
    fs.writeFileSync(path.join(cachedFixtureDir, 'sub_vi.m3u8'), subProg);
    fs.writeFileSync(
      path.join(cachedFixtureDir, 'master.m3u8'),
      [
        '#EXTM3U',
        '#EXT-X-VERSION:3',
        '#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="Tiếng Việt",LANGUAGE="vi",DEFAULT=NO,AUTOSELECT=YES,URI="sub_vi.m3u8"',
        '#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1920x1080,NAME="1080p",SUBTITLES="subs"',
        'v0.m3u8',
        '#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,NAME="720p",SUBTITLES="subs"',
        'v1.m3u8',
        '',
      ].join('\n')
    );

    report.benchmarks.videoTTFF.backendPlaylistFirstHit = await measureVideoTTFF(
      browser,
      '/xem-phim/audit-local-hls-fixture/tap-1',
      '05b_desktop_watch_fixture_playing',
      { width: 1440, height: 900 },
      15000
    );
    report.benchmarks.videoTTFF.backendPlaylistWarmHit = await measureVideoTTFF(
      browser,
      '/xem-phim/audit-local-hls-fixture/tap-1',
      null,
      { width: 1440, height: 900 },
      15000
    );
    console.error('[stage] 2: Desktop storefront behaviors...');

    // =========================================================================
    // PART 2: REAL-USER STOREFRONT BEHAVIORS (DESKTOP 1440x900)
    // =========================================================================
    const dCtx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: 'vi-VN' });
    await dCtx.addInitScript(PERF_INIT_SCRIPT);
    const page = await dCtx.newPage();
    page.on('console', (m) => {
      if (m.type() === 'error') report.consoleErrors.push(`[desktop] ${m.text().slice(0, 220)}`);
    });
    page.on('pageerror', (e) => report.pageErrors.push(`[desktop] ${String(e).slice(0, 240)}`));

    await page.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded', timeout: 30000 });
    await wait(1600); // allow baseline SW first-visit reload if any to settle
    await page.waitForSelector('section[aria-roledescription="carousel"] h1', { timeout: 10000 }).catch(() => {});
    await wait(500);
    const sHomeDesktop = await saveShot(page, '01_desktop_home_hero', false);
    report.screenshots.push({ ...sHomeDesktop, caption: 'Desktop 1440x900 Homepage Hero' });
    report.diagnostics.desktopHome = await runUiUxDiagnostics(page, 'desktop-home-1440x900');

    // 2A. Hero Banner checks (height, next-section peek, pause/resume, dots, semantic <a href>, reduced-motion)
    const heroBefore = await page.evaluate(() => {
      const hero = document.querySelector('section[aria-roledescription="carousel"]');
      const rect = hero ? hero.getBoundingClientRect() : null;
      const h1 = hero ? hero.querySelector('h1')?.innerText?.trim() : null;
      const firstH2 = document.querySelector('main h2');
      const h2Top = firstH2 ? firstH2.getBoundingClientRect().top : null;
      const watchLink = hero ? hero.querySelector('a[href^="/xem-phim/"]')?.getAttribute('href') : null;
      const detailLink = hero ? hero.querySelector('a[href^="/phim/"]')?.getAttribute('href') : null;
      const dots = hero ? hero.querySelectorAll('[role="tab"]').length : 0;
      return {
        heroHeight: rect ? Math.round(rect.height) : null,
        heroBottom: rect ? Math.round(rect.bottom) : null,
        firstShelfH2Top: h2Top ? Math.round(h2Top) : null,
        nextHeadingPeeksIntoFirstScreen: h2Top !== null && h2Top < window.innerHeight,
        initialTitle: h1,
        watchLink,
        detailLink,
        dotsCount: dots,
      };
    });

    // Click Pause button on Hero
    const pauseBtn = page.locator('section[aria-roledescription="carousel"] button[aria-pressed]').first();
    const pauseBefore = await pauseBtn.getAttribute('aria-pressed');
    await pauseBtn.click();
    const pauseAfter = await pauseBtn.getAttribute('aria-pressed');
    await pauseBtn.click(); // resume

    // Click indicator dot #2
    let dotChangedSlide = false;
    const dot2 = page.locator('section[aria-roledescription="carousel"] [role="tab"]').nth(1);
    if ((await dot2.count()) > 0) {
      await dot2.click();
      await wait(350);
      const titleAfterDot = await page.locator('section[aria-roledescription="carousel"] h1').innerText();
      dotChangedSlide = titleAfterDot.trim() !== heroBefore.initialTitle;
    }

    // Check reduced-motion stops auto-advance
    const rmCtx = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      reducedMotion: 'reduce',
      locale: 'vi-VN',
    });
    const rmPage = await rmCtx.newPage();
    await rmPage.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded', timeout: 25000 });
    await wait(1600);
    await rmPage.waitForSelector('section[aria-roledescription="carousel"] h1', { timeout: 10000 }).catch(() => {});
    const rmTitle0 = await rmPage.locator('section[aria-roledescription="carousel"] h1').innerText().catch(() => '');
    await wait(7000);
    const rmTitle1 = await rmPage.locator('section[aria-roledescription="carousel"] h1').innerText().catch(() => '');
    await rmCtx.close();

    // Check all Homepage shelves & Anime/TV non-duplication
    const shelvesCheck = await page.evaluate(() => {
      const sections = Array.from(document.querySelectorAll('main section'));
      const out = sections
        .filter((s) => s.querySelector('h2'))
        .map((s) => {
          const title = s.querySelector('h2').innerText.trim();
          const slugs = Array.from(s.querySelectorAll('a[href^="/phim/"]')).map((a) =>
            a.getAttribute('href').replace('/phim/', '')
          );
          return { title, count: slugs.length, slugs: slugs.slice(0, 12) };
        });
      const series = out.find((x) => x.title.toUpperCase().includes('PHIM BỘ'));
      const anime = out.find((x) => x.title.toUpperCase().includes('ANIME') || x.title.toUpperCase().includes('HOẠT HÌNH'));
      const tvShows = out.find((x) => x.title.toUpperCase().includes('TV SHOWS'));
      const seriesSet = new Set(series?.slugs || []);
      const animeOverlap = anime ? anime.slugs.filter((s) => seriesSet.has(s)).length : 0;
      const tvOverlap = tvShows ? tvShows.slugs.filter((s) => seriesSet.has(s)).length : 0;
      return {
        shelves: out.map((x) => ({ title: x.title, count: x.count })),
        animeDuplicateOfSeries: anime ? animeOverlap === anime.slugs.length && anime.slugs.length > 0 : false,
        tvDuplicateOfSeries: tvShows ? tvOverlap === tvShows.slugs.length && tvShows.slugs.length > 0 : false,
        animeOverlap,
        tvOverlap,
      };
    });

    report.storefront.hero = {
      ...heroBefore,
      pauseBefore,
      pauseAfter,
      pauseToggleWorks: pauseBefore === 'false' && pauseAfter === 'true',
      dotChangedSlide,
      reducedMotionStopsAutoAdvance: rmTitle0 !== '' && rmTitle0 === rmTitle1,
    };
    report.storefront.shelves = shelvesCheck;

    // 2B. Grid vs Table View toggle on Homepage
    const tableBtn = page.getByRole('button', { name: /Table View/i });
    const gridBtn = page.getByRole('button', { name: /Grid View/i });
    await tableBtn.click();
    await wait(300);
    const tableState = await page.evaluate(() => {
      const tbl = document.querySelector('table');
      const rows = tbl ? tbl.querySelectorAll('tbody tr').length : 0;
      return { tableVisible: !!tbl, rowCount: rows };
    });
    const tableDiag = await runUiUxDiagnostics(page, 'desktop-home-table');
    await gridBtn.click();
    await wait(250);
    report.storefront.gridVsTable = {
      ...tableState,
      tableUnder44Count: tableDiag.under44Count,
      tableContrastFails: tableDiag.contrastFailCount,
    };

    // 2C. My List / Favorites: add from MovieCard -> verify Header badge live update -> /yeu-thich & /danh-sach-cua-toi -> reload persistence -> remove
    const firstFavBtn = page.locator('main button[aria-label^="Lưu phim"]').first();
    const favMovieLabel = await firstFavBtn.getAttribute('aria-label');
    await firstFavBtn.click();
    await wait(250);
    const headerFavBadgeLive = await page.evaluate(() => {
      const a = document.querySelector('header a[href="/yeu-thich"]');
      return a ? a.innerText.trim() : null;
    });

    // Check `/danh-sach-cua-toi` route behavior explicitly!
    await page.goto(`${BASE_URL}/danh-sach-cua-toi`, { waitUntil: 'domcontentloaded' });
    await wait(300);
    const danhSachRouteTitle = await page.evaluate(() => document.querySelector('h1')?.innerText?.trim() || '');
    const danhSachRendersMyList = danhSachRouteTitle.toLowerCase().includes('yêu thích') || danhSachRouteTitle.toLowerCase().includes('danh sách');

    // Now open real `/yeu-thich` route from Header
    await page.goto(`${BASE_URL}/yeu-thich`, { waitUntil: 'domcontentloaded' });
    await wait(400);
    const myListBeforeReload = await page.locator('main a[href^="/phim/"]').count();
    await page.reload({ waitUntil: 'domcontentloaded' });
    await wait(400);
    const myListAfterReload = await page.locator('main a[href^="/phim/"]').count();
    const myListDiag = await runUiUxDiagnostics(page, 'desktop-mylist');
    // Remove favorite
    const removeFavBtn = page.locator('main button[aria-label^="Bỏ lưu phim"]').first();
    if ((await removeFavBtn.count()) > 0) {
      await removeFavBtn.click();
      await wait(300);
    }
    const myListAfterRemove = await page.locator('main a[href^="/phim/"]').count();
    const headerFavBadgeAfterRemove = await page.evaluate(() => {
      const a = document.querySelector('header a[href="/yeu-thich"]');
      return a ? a.innerText.trim() : null;
    });

    report.storefront.myList = {
      favMovieLabel,
      headerFavBadgeLive,
      danhSachCuaToiRouteRendersMyList: danhSachRendersMyList,
      danhSachCuaToiH1: danhSachRouteTitle,
      myListBeforeReload,
      myListAfterReload,
      myListAfterRemove,
      headerFavBadgeAfterRemove,
      myListDiagSummary: {
        headingSkips: myListDiag.headingSkips,
        contrastFailCount: myListDiag.contrastFailCount,
        under44Count: myListDiag.under44Count,
      },
    };

    // 2D. Category Navigation (`<a href>`, `aria-current`), FilterBar, Sort, Pagination
    await page.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });
    const navMeta = await page.evaluate(() => {
      const links = Array.from(document.querySelectorAll('header nav a'));
      return {
        allLinksHaveHref: links.every((a) => !!a.getAttribute('href')),
        homeAriaCurrent: document.querySelector('header nav a[href="/"]')?.getAttribute('aria-current'),
      };
    });
    await page.locator('header nav a[href="/danh-sach/phim-bo"]').click();
    await wait(600);
    const catAriaCurrent = await page.evaluate(() => ({
      path: window.location.pathname,
      ariaCurrent: document.querySelector('header nav a[href="/danh-sach/phim-bo"]')?.getAttribute('aria-current'),
    }));

    // Test FilterBar: type, genre, country, year, sort (latest, year_desc, score, name_asc), reset
    await page.goto(`${BASE_URL}/danh-sach/phim-moi`, { waitUntil: 'domcontentloaded' });
    await wait(500);
    const getFirstTitles = async () =>
      await page.evaluate(() =>
        Array.from(document.querySelectorAll('main h3')).slice(0, 6).map((h) => h.innerText.trim())
      );

    const titlesLatest = await getFirstTitles();
    await page.selectOption('#filter-sort', 'name_asc');
    await wait(600);
    const titlesNameAsc = await getFirstTitles();
    await page.selectOption('#filter-sort', 'year_desc');
    await wait(600);
    const titlesYearDesc = await getFirstTitles();
    await page.selectOption('#filter-sort', 'score');
    await wait(600);
    const titlesScore = await getFirstTitles();
    await page.selectOption('#filter-category', 'phim-le');
    await wait(600);
    const afterCategoryCount = await page.locator('main a[href^="/phim/"]').count();
    await page.selectOption('#filter-year', '2026');
    await wait(600);
    const afterYearCount = await page.locator('main a[href^="/phim/"]').count();
    await page.selectOption('#filter-genre', 'hanh-dong');
    await wait(600);
    const afterGenreCount = await page.locator('main a[href^="/phim/"]').count();
    await page.selectOption('#filter-country', 'my');
    await wait(600);
    const afterCountryCount = await page.locator('main a[href^="/phim/"]').count();

    const resetBtn = page.getByRole('button', { name: /Đặt lại/i });
    const resetVisible = await resetBtn.isVisible();
    if (resetVisible) {
      await resetBtn.click();
      await wait(600);
    }
    const afterResetSort = await page.locator('#filter-sort').inputValue();
    const sCatalog = await saveShot(page, '02_desktop_catalog_filter', false);
    report.screenshots.push({ ...sCatalog, caption: 'Desktop Catalog FilterBar & Grid' });

    // Pagination check (click page 2 if present)
    const p1Titles = await getFirstTitles();
    let paginationWorks = false;
    const page2Btn = page.locator('main button', { hasText: /^2$/ }).first();
    if ((await page2Btn.count()) > 0 && (await page2Btn.isVisible())) {
      await page2Btn.click();
      await wait(700);
      const p2Titles = await getFirstTitles();
      paginationWorks = p2Titles.length > 0 && JSON.stringify(p2Titles) !== JSON.stringify(p1Titles);
    }

    report.storefront.categoryAndFilters = {
      ...navMeta,
      catAriaCurrent,
      sortLatestSample: titlesLatest.slice(0, 3),
      sortNameAscSample: titlesNameAsc.slice(0, 3),
      sortYearDescSample: titlesYearDesc.slice(0, 3),
      sortScoreSample: titlesScore.slice(0, 3),
      sortChangesOrder: JSON.stringify(titlesLatest) !== JSON.stringify(titlesNameAsc),
      afterCategoryCount,
      afterYearCount,
      afterGenreCount,
      afterCountryCount,
      resetVisible,
      afterResetSort,
      paginationWorks,
    };

    // 2E. Live Search (Vietnamese, English, partial, empty + reset, XSS probe, Enter cancels dropdown, Escape, Clear button)
    await page.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });
    const searchInput = page.locator('header input[type="search"]').first();
    let xssTriggered = false;
    page.on('dialog', async (d) => {
      xssTriggered = true;
      await d.dismiss();
    });

    // Vietnamese
    await searchInput.fill('Người Nhện');
    await wait(450);
    const viResults = await page.locator('#live-search-suggestions [role="option"]').count();

    // Clear button
    const clearSearchBtn = page.locator('header button[aria-label="Xóa từ khóa tìm kiếm"]');
    const clearBtnVisible = await clearSearchBtn.isVisible();
    if (clearBtnVisible) await clearSearchBtn.click();
    await wait(200);
    const clearedVal = await searchInput.inputValue();

    // English
    await searchInput.fill('Spider');
    await wait(450);
    const enResults = await page.locator('#live-search-suggestions [role="option"]').count();

    // Escape closes dropdown
    await searchInput.press('Escape');
    await wait(200);
    const dropdownAfterEsc = await page.locator('#live-search-suggestions').count();

    // Partial + Enter immediately cancels pending dropdown
    await searchInput.fill('');
    await searchInput.type('Spid', { delay: 15 });
    await searchInput.press('Enter');
    await wait(600);
    const enterUrl = page.url();
    const dropdownAfterEnter = await page.locator('#live-search-suggestions').count();

    // Empty state + Reset
    await searchInput.fill('zzzznotfound99999');
    await searchInput.press('Enter');
    await wait(700);
    const emptyText = await page.locator('main').innerText();
    const emptyResetVisible = await page.locator('main button', { hasText: /Đặt lại|Về trang chủ/i }).first().isVisible().catch(() => false);

    // XSS probe
    await searchInput.fill('<img src=x onerror=alert(1)>');
    await searchInput.press('Enter');
    await wait(600);
    const xssDomInjected = await page.evaluate(() => document.querySelectorAll('img[src="x"]').length);

    report.storefront.liveSearch = {
      viResults,
      clearBtnVisible,
      clearedVal,
      enResults,
      dropdownAfterEsc,
      enterNavigatedToSearch: enterUrl.includes('/tim-kiem?keyword=Spid'),
      dropdownStayedClosedAfterEnter: dropdownAfterEnter === 0,
      emptyStateShown: emptyText.toLowerCase().includes('không tìm thấy'),
      emptyResetVisible,
      xssTriggered,
      xssDomInjected,
    };

    // 2F. Movie Detail Page (Single Movie + Multi-Episode Series + Synopsis expand/collapse + Related + SPA Back/Forward)
    await page.goto(`${BASE_URL}/phim/spider-man-brand-new-day`, { waitUntil: 'domcontentloaded' });
    await page.waitForSelector('main h1', { timeout: 10000 }).catch(() => {});
    await wait(500);
    const singleDetail = await page.evaluate(() => ({
      h1: document.querySelector('h1')?.innerText?.trim() || '',
      serverButtons: Array.from(document.querySelectorAll('main button')).filter((b) =>
        /vietsub|server|thuyết minh|lồng tiếng/i.test(b.innerText)
      ).length,
      relatedCards: document.querySelectorAll('main section a[href^="/phim/"]').length,
    }));
    const sDetailSingle = await saveShot(page, '03_desktop_detail_single', false);
    report.screenshots.push({ ...sDetailSingle, caption: 'Desktop Movie Detail (Single + Multi-Server)' });

    // Multi-episode series (`light-to-the-night` has 28 episodes -> triggers range tabs & episode search!)
    await page.goto(`${BASE_URL}/phim/light-to-the-night`, { waitUntil: 'domcontentloaded' });
    await page.waitForSelector('main h1', { timeout: 10000 }).catch(() => {});
    await wait(500);
    const seriesDetail = await page.evaluate(() => {
      const epBtns = Array.from(document.querySelectorAll('main button')).filter((b) => /^Tập\s*\d+|^\d+$/.test(b.innerText.trim()));
      const expandBtn = Array.from(document.querySelectorAll('main button')).find((b) => /xem thêm|thu gọn/i.test(b.innerText));
      return {
        h1: document.querySelector('h1')?.innerText?.trim() || '',
        episodeButtonsVisible: epBtns.length,
        hasSynopsisExpandBtn: !!expandBtn,
      };
    });
    // Test SPA Back / Forward
    await page.goBack();
    await wait(500);
    const backUrl = page.url();
    await page.goForward();
    await wait(500);
    const forwardUrl = page.url();
    const sDetailSeries = await saveShot(page, '04_desktop_detail_series', false);
    report.screenshots.push({ ...sDetailSeries, caption: 'Desktop Series Detail (28 Episodes Grid)' });

    report.storefront.detailPages = {
      singleDetail,
      seriesDetail,
      spaBackWorks: backUrl.includes('/phim/spider-man-brand-new-day'),
      spaForwardWorks: forwardUrl.includes('/phim/light-to-the-night'),
    };

    // =========================================================================
    // PART 3: COMPREHENSIVE VIDEO PLAYER BEHAVIOR AUDIT (LOCAL MULTI-VARIANT HLS FIXTURE)
    // =========================================================================
    const pCtx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: 'vi-VN' });
    await pCtx.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: BASE_URL });
    const pPage = await pCtx.newPage();
    pPage.on('console', (m) => {
      if (m.type() === 'error') report.consoleErrors.push(`[player] ${m.text().slice(0, 220)}`);
    });
    pPage.on('pageerror', (e) => report.pageErrors.push(`[player] ${String(e).slice(0, 240)}`));

    let forceServer0Fail403 = false;
    await pPage.route('**/api/stream/audit-local-hls-fixture/**', async (route) => {
      const reqUrl = route.request().url();
      const u = new URL(reqUrl);
      const serverParam = u.searchParams.get('server');
      const isServer0 = !serverParam || serverParam === '0';
      if (forceServer0Fail403 && isServer0 && u.pathname.endsWith('master.m3u8')) {
        await route.fulfill({ status: 403, contentType: 'text/plain', body: 'Simulated Server 0 HTTP 403' });
        return;
      }
      // Map /api/stream/audit-local-hls-fixture/(ep/N/)?<file> -> local HLS server
      const suffix = u.pathname
        .replace(/^\/api\/stream\/audit-local-hls-fixture\//, '')
        .replace(/^ep\/\d+\//, '');
      const upstream = `${hlsBaseUrl}/${suffix}`;
      const resp = await new Promise((resolve, reject) => {
        http.get(upstream, (r) => {
          const chunks = [];
          r.on('data', (c) => chunks.push(c));
          r.on('end', () => resolve({ status: r.statusCode, headers: r.headers, body: Buffer.concat(chunks) }));
        }).on('error', reject);
      });
      await route.fulfill({
        status: resp.status,
        contentType: resp.headers['content-type'] || 'application/octet-stream',
        body: resp.body,
      });
    });

    console.error('[stage] 3: Full Video Player behavior audit (local multi-variant HLS)...');
    await pPage.goto(`${BASE_URL}/xem-phim/audit-local-hls-fixture/tap-1`, { waitUntil: 'domcontentloaded', timeout: 25000 });
    // Wait until fixture video plays
    for (let i = 0; i < 40; i++) {
      let ok = false;
      try {
        ok = await pPage.evaluate(() => {
          const v = document.querySelector('video');
          if (!v) return false;
          if (v.paused) {
            v.muted = true;
            v.play().catch(() => {});
          }
          return v.readyState >= 2 && v.duration > 10;
        });
      } catch (_) {}
      if (ok) break;
      await wait(250);
    }
    await wait(600);

    const wakeControls = async (pg) => {
      await pg.evaluate(() => {
        const v = document.querySelector('video');
        if (v) v.scrollIntoView({ block: 'center', behavior: 'instant' });
      });
      await wait(120);
      const box = await pg.locator('video').first().boundingBox().catch(() => null);
      if (box) {
        await pg.mouse.move(box.x + box.width * 0.5, box.y + box.height * 0.5);
        await pg.mouse.move(box.x + box.width * 0.5, box.y + box.height - 25);
        await wait(250);
      }
    };
    await wakeControls(pPage);
    // 3.1 Play / Pause (button, video click, Space, K) + Timestamp visibility & tabular-nums
    const playPauseCheck = {};
    // Timestamp check
    const timestampInfo = await pPage.evaluate(() => {
      const spans = Array.from(document.querySelectorAll('span, div')).filter((el) =>
        /^\d{2}:\d{2}\s*\/\s*\d{2}:\d{2}/.test((el.innerText || '').trim())
      );
      const target = spans[spans.length - 1];
      if (!target) return { found: false };
      const st = getComputedStyle(target);
      return {
        found: true,
        text: target.innerText.trim(),
        display: st.display,
        fontVariantNumeric: st.fontVariantNumeric,
        hasTabularNums: st.fontVariantNumeric.includes('tabular-nums'),
      };
    });
    playPauseCheck.timestamp = timestampInfo;

    // Pause via button
    const pausePlayBtn = pPage.locator('button[aria-label="Tạm dừng"], button[aria-label="Phát"]').first();
    const pausedBeforeBtn = await pPage.evaluate(() => document.querySelector('video')?.paused);
    await pausePlayBtn.click();
    await wait(200);
    const pausedAfterBtn = await pPage.evaluate(() => document.querySelector('video')?.paused);
    playPauseCheck.buttonToggleWorks = pausedBeforeBtn !== pausedAfterBtn;

    // Video surface click toggle
    const vBox = await pPage.locator('video').first().boundingBox();
    if (vBox) {
      await pPage.mouse.click(vBox.x + vBox.width / 2, vBox.y + vBox.height / 2);
      await wait(300);
    }
    const pausedAfterSurfaceClick = await pPage.evaluate(() => document.querySelector('video')?.paused);
    playPauseCheck.videoClickToggleWorks = pausedAfterSurfaceClick !== pausedAfterBtn;

    // Blur any focused button before global keyboard shortcuts
    await pPage.evaluate(() => (document.activeElement)?.blur?.());
    // Space key toggle
    await pPage.keyboard.press('Space');
    await wait(200);
    const pausedAfterSpace = await pPage.evaluate(() => document.querySelector('video')?.paused);
    playPauseCheck.spaceKeyToggleWorks = pausedAfterSpace !== pausedAfterSurfaceClick;

    // K key toggle
    await pPage.keyboard.press('KeyK');
    await wait(200);
    const pausedAfterK = await pPage.evaluate(() => document.querySelector('video')?.paused);
    playPauseCheck.kKeyToggleWorks = pausedAfterK !== pausedAfterSpace;

    // Ensure playing for seek tests
    await pPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v && v.paused) { v.muted = true; v.play().catch(() => {}); }
    });
    report.videoPlayer.playPause = playPauseCheck;

    // 3.2 Seekbar scrub drag + hover tooltip + slider keyboard + J/L + 0-9 jump keys
    const seekCheck = {};
    const slider = pPage.locator('[role="slider"][aria-label="Thanh tua thời gian"]').first();
    const sBox = await slider.boundingBox();
    if (sBox) {
      // Hover for preview tooltip
      await pPage.mouse.move(sBox.x + sBox.width * 0.5, sBox.y + sBox.height / 2);
      await wait(200);
      seekCheck.hoverTooltipVisible = await pPage.evaluate(() => {
        const s = document.querySelector('[role="slider"][aria-label="Thanh tua thời gian"]');
        if (!s) return false;
        const t = Array.from(s.querySelectorAll('div,span')).find((el) => /^\d{2}:\d{2}$/.test((el.innerText || '').trim()));
        return !!t;
      });
      // Scrub drag from 30% to 50%
      await pPage.mouse.move(sBox.x + sBox.width * 0.3, sBox.y + sBox.height / 2);
      await pPage.mouse.down();
      await pPage.mouse.move(sBox.x + sBox.width * 0.5, sBox.y + sBox.height / 2, { steps: 5 });
      await pPage.mouse.up();
      await wait(250);
      const tAfterScrub = await pPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
      seekCheck.scrubDragTime = Number(tAfterScrub.toFixed(2));
      seekCheck.scrubDragWorks = tAfterScrub > 12 && tAfterScrub < 24;

      // Slider keyboard ArrowRight (+5s) / ArrowLeft (-5s)
      await slider.focus();
      const tBeforeSliderKey = await pPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
      await pPage.keyboard.press('ArrowRight');
      await wait(150);
      const tAfterSliderRight = await pPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
      await pPage.keyboard.press('ArrowLeft');
      await wait(150);
      const tAfterSliderLeft = await pPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
      seekCheck.sliderArrowRightWorks = tAfterSliderRight > tBeforeSliderKey + 2;
      seekCheck.sliderArrowLeftWorks = tAfterSliderLeft < tAfterSliderRight - 2;
    }

    // Blur slider -> test global J (-10s), L (+10s), and 0-9 percentage jump (e.g. '5' -> 50%)
    await pPage.evaluate(() => (document.activeElement)?.blur?.());
    await pPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v) v.currentTime = 15;
    });
    await wait(150);
    await pPage.keyboard.press('KeyJ');
    await wait(150);
    const tAfterJ = await pPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
    await pPage.keyboard.press('KeyL');
    await wait(150);
    const tAfterL = await pPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
    seekCheck.jRewind10Works = tAfterJ <= 6.5;
    seekCheck.lForward10Works = tAfterL >= 13.5;

    // Test digit '5' (50% of 36s = ~18s) from 3s
    await pPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v) v.currentTime = 3;
    });
    await wait(150);
    await pPage.keyboard.press('Digit5');
    await wait(200);
    const tAfterDigit5 = await pPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
    seekCheck.digit0to9JumpWorks = tAfterDigit5 >= 15 && tAfterDigit5 <= 22;
    seekCheck.tAfterDigit5 = Number(tAfterDigit5.toFixed(2));
    report.videoPlayer.seek = seekCheck;

    // 3.3 Mute (M) & Volume slider & ArrowUp/ArrowDown
    await pPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v) { v.muted = false; v.volume = 0.5; }
    });
    await pPage.keyboard.press('KeyM');
    await wait(150);
    const mutedAfterM = await pPage.evaluate(() => document.querySelector('video')?.muted);
    await pPage.keyboard.press('KeyM');
    await wait(150);
    const unmutedAfterM = await pPage.evaluate(() => !document.querySelector('video')?.muted);
    await pPage.keyboard.press('ArrowUp');
    await wait(150);
    const volAfterUp = await pPage.evaluate(() => Number((document.querySelector('video')?.volume || 0).toFixed(2)));
    await pPage.keyboard.press('ArrowDown');
    await wait(150);
    const volAfterDown = await pPage.evaluate(() => Number((document.querySelector('video')?.volume || 0).toFixed(2)));
    report.videoPlayer.volumeAndMute = {
      mutedAfterM,
      unmutedAfterM,
      volAfterUp,
      volAfterDown,
      arrowUpWorks: volAfterUp > 0.5,
      arrowDownWorks: volAfterDown < volAfterUp,
    };

    // 3.4 Settings 4-Tab Menu: Quality, Subtitles/Audio, Speed/Pitch, Nâng cao (Data Saver, Night Mode, Ambient, Boost, EQ, Color Filters)
    const ensureSettingsOpen = async () => {
      const open = await pPage.locator('[role="tablist"][aria-label="Nhóm cài đặt trình phát"]').isVisible().catch(() => false);
      if (!open) {
        await wakeControls(pPage);
        await pPage.locator('button[aria-label="Cài đặt chất lượng và trình phát"]').first().click();
        await wait(250);
      }
    };
    await ensureSettingsOpen();
    await wait(200);
    const sSettingsDesktop = await saveShot(pPage, '07_desktop_player_4tab_settings', false);
    report.screenshots.push({ ...sSettingsDesktop, caption: 'Desktop Video Player 4-Tab Settings Menu' });

    const tabsCount = await pPage.locator('[role="tablist"][aria-label="Nhóm cài đặt trình phát"] [role="tab"]').count();
    const settingsPopoverBg = await pPage.evaluate(() => {
      const tl = document.querySelector('[role="tablist"][aria-label="Nhóm cài đặt trình phát"]');
      return tl && tl.parentElement ? getComputedStyle(tl.parentElement).backgroundColor : null;
    });
    // Tab 1: Quality (1080p, 720p, Auto) + Auto-Next
    const has1080p = (await pPage.locator('button', { hasText: /1080p/ }).count()) > 0;
    const has720p = (await pPage.locator('button', { hasText: /720p/ }).count()) > 0;
    const hasAuto = (await pPage.locator('button', { hasText: /Tự động/ }).count()) > 0;
    if (has720p) {
      await pPage.locator('button', { hasText: /720p/ }).first().click();
      await wait(250);
    }
    const savedQualityLs = await pPage.evaluate(() => localStorage.getItem('bofilm_player_quality'));
    // Re-open settings if quality selection auto-closed popover
    await ensureSettingsOpen();
    // Auto-Next toggle
    const autoNextBtn = pPage.locator('button', { hasText: /Đang bật|Đã tắt/ }).first();
    const autoNextBefore = await autoNextBtn.getAttribute('aria-pressed').catch(() => null);
    if ((await autoNextBtn.count()) > 0) {
      await autoNextBtn.click();
      await wait(150);
    }
    const autoNextAfter = await autoNextBtn.getAttribute('aria-pressed').catch(() => null);

    // Tab 2: Subtitles & Audio Tracks
    await ensureSettingsOpen();
    await pPage.getByRole('tab', { name: /Phụ đề/i }).click();
    await wait(250);
    const hasHlsViSub = (await pPage.locator('button', { hasText: /Tiếng Việt/i }).count()) > 0;
    if (hasHlsViSub) {
      await pPage.locator('button', { hasText: /Tiếng Việt/i }).first().click();
      await wait(200);
    }
    await ensureSettingsOpen();
    await pPage.getByRole('tab', { name: /Phụ đề/i }).click();
    await wait(150);
    // Upload custom .vtt subtitle
    await pPage.locator('input[type="file"][accept*=".vtt"]').setInputFiles(customVttPath);
    await wait(300);
    const customSubUploaded = await pPage.evaluate(() => {
      const v = document.querySelector('video');
      const tracks = document.querySelectorAll('video track');
      const showingTextTracks = v ? Array.from(v.textTracks).filter((t) => t.mode === 'showing').length : 0;
      return {
        trackCount: tracks.length,
        showingTextTracks,
        hasRemoveBtn: !!Array.from(document.querySelectorAll('button')).find((b) => b.innerText.trim() === 'Gỡ'),
      };
    });
    // Adjust subtitle delay (+0.5s) and size ('Lớn')
    const subPlusBtn = pPage.locator('button', { hasText: '+0.5s' }).first();
    if ((await subPlusBtn.count()) > 0) await subPlusBtn.click();
    const subLargeBtn = pPage.locator('button', { hasText: 'Lớn' }).first();
    if ((await subLargeBtn.count()) > 0) await subLargeBtn.click();
    await wait(150);

    // Tab 3: Speed & Pitch
    await ensureSettingsOpen();
    await pPage.getByRole('tab', { name: /Tốc độ/i }).click();
    await wait(200);
    await pPage.locator('button', { hasText: '1.5x' }).first().click();
    await wait(200);
    const rateAfter15x = await pPage.evaluate(() => document.querySelector('video')?.playbackRate);
    await ensureSettingsOpen();
    await pPage.getByRole('tab', { name: /Tốc độ/i }).click();
    await wait(150);
    const pitchBtn = pPage.locator('button', { hasText: /Giữ cao độ/i }).first();
    const pitchBefore = await pitchBtn.getAttribute('aria-pressed');
    await pitchBtn.click();
    await wait(150);
    const pitchAfter = await pitchBtn.getAttribute('aria-pressed');
    await pitchBtn.click(); // restore true

    // Tab 4: Nâng cao (Audio Saver, Night Mode DRC, Ambient Glow, Audio Boost, EQ, Color Filters)
    await ensureSettingsOpen();
    await pPage.getByRole('tab', { name: /Nâng cao/i }).click();
    await wait(250);
    const audioSaverBtn = pPage.locator('button', { hasText: /Tiết kiệm dữ liệu/i }).first();
    await audioSaverBtn.click();
    await wait(300);
    const audioSaverState = await pPage.evaluate(() => ({
      ls: localStorage.getItem('bofilm_player_audio_saver'),
      pressed: Array.from(document.querySelectorAll('button')).find((b) => /Tiết kiệm dữ liệu/i.test(b.innerText))?.getAttribute('aria-pressed'),
      overlayVisible: document.body.innerText.includes('Chế độ chỉ nghe âm thanh') || document.body.innerText.includes('Tiết kiệm dữ liệu'),
    }));
    // Turn off audioSaver after verifying so video displays for color filter test
    await audioSaverBtn.click();
    await wait(200);

    // Night Mode DRC
    const nightBtn = pPage.locator('button', { hasText: /ban đêm/i }).first();
    await nightBtn.click();
    await wait(200);
    const nightModeState = await pPage.evaluate(() => localStorage.getItem('bofilm_player_night_audio'));

    // Ambient Glow
    const ambientBtn = pPage.locator('button', { hasText: /Hào quang/i }).first();
    await ambientBtn.click();
    await wait(200);
    const ambientState = await pPage.evaluate(() => localStorage.getItem('bofilm_player_ambient_glow'));

    // Audio Boost 150%
    await pPage.locator('button', { hasText: '150%' }).first().click();
    await wait(250);
    const boostState = await pPage.evaluate(() => ({
      ls: localStorage.getItem('bofilm_player_boost'),
      headerHas150Badge: document.body.innerText.includes('150%'),
    }));

    // Equalizer presets
    const eqTested = [];
    for (const label of ['Tăng trầm', 'Nổi thoại', 'Vây kín', 'Phẳng']) {
      const btn = pPage.locator('button', { hasText: label }).first();
      if ((await btn.count()) > 0) {
        await btn.click();
        await wait(100);
        eqTested.push(label);
      }
    }

    // Color Filters: Cinema preset + Vivid + Warm + Night + slider + Reset + Persistence check!
    await pPage.locator('button', { hasText: /Cinema/i }).first().click();
    await wait(200);
    const filterCinema = await pPage.evaluate(() => document.querySelector('video')?.style.filter || '');
    await pPage.locator('button', { hasText: /Vivid/i }).first().click();
    await wait(150);
    const filterVivid = await pPage.evaluate(() => document.querySelector('video')?.style.filter || '');
    // Verify Reset button works
    await pPage.locator('button', { hasText: 'Đặt lại' }).first().click();
    await wait(150);
    const filterAfterReset = await pPage.evaluate(() => document.querySelector('video')?.style.filter || '');
    // Re-apply Warm preset to verify persistence across reload!
    await pPage.locator('button', { hasText: /Warm/i }).first().click();
    await wait(200);
    const filterWarm = await pPage.evaluate(() => document.querySelector('video')?.style.filter || '');
    const sSettingsFx = await saveShot(pPage, '08_desktop_player_fx_tab', false);
    report.screenshots.push({ ...sSettingsFx, caption: 'Desktop Player Advanced Audio & Color Filter Tab' });

    // Close settings menu
    await pPage.keyboard.press('Escape');
    await wait(200);

    // 3.5 Reload page & verify Quality (720p), Speed (1.5x), and Color Filter (Warm) persistence!
    // First advance video > 8s and pause/timeupdate so Continue Watching & Watch History entries are created!
    await pPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v) {
        v.currentTime = 12;
        v.dispatchEvent(new Event('timeupdate'));
        v.pause();
      }
    });
    await wait(600);

    await pPage.reload({ waitUntil: 'domcontentloaded', timeout: 25000 });
    await wait(1500);
    const persistenceAfterReload = await pPage.evaluate(() => ({
      filter: document.querySelector('video')?.style.filter || '',
      playbackRate: document.querySelector('video')?.playbackRate,
      qualityLs: localStorage.getItem('bofilm_player_quality'),
      prefsLs: localStorage.getItem('bofilm_player_prefs'),
      historyCount: JSON.parse(localStorage.getItem('bofilm_history') || '[]').length,
      resumeKeys: Object.keys(localStorage).filter((k) => k.startsWith('bofilm_resume_')),
    }));

    // 3.6 Top-bar features: Theater (T + Esc), Dimmer (button + D key), PiP button, Fullscreen (F), Stats for Nerds (button + I key), Stream Health, Shortcuts dialog (? + Esc), Share timestamp modal, Reload button (Web Audio recovery!)
    // Theater via T key
    await pPage.evaluate(() => (document.activeElement)?.blur?.());
    await pPage.keyboard.press('KeyT');
    await wait(250);
    const theaterOnViaT = await pPage.locator('button[aria-label="Thoát chế độ rạp chiếu"]').isVisible().catch(() => false);
    await pPage.keyboard.press('Escape');
    await wait(250);
    const theaterOffViaEsc = !(await pPage.locator('button[aria-label="Thoát chế độ rạp chiếu"]').isVisible().catch(() => false));

    // Dimmer via D key vs button
    await pPage.keyboard.press('KeyD');
    await wait(200);
    const dimmerViaDKey = await pPage.locator('[title="Bấm vào đây để bật lại đèn"]').isVisible().catch(() => false);
    if (dimmerViaDKey) {
      await pPage.keyboard.press('KeyD');
      await wait(150);
    }
    const dimmerBtn = pPage.locator('button[aria-label="Tắt đèn rạp chiếu"]').first();
    await dimmerBtn.click();
    await wait(200);
    const dimmerViaBtn = await pPage.locator('[title="Bấm vào đây để bật lại đèn"]').isVisible().catch(() => false);
    if (dimmerViaBtn) {
      await pPage.locator('button[aria-label="Bật lại đèn nền"]').first().click();
      await wait(150);
    }

    // Stats for Nerds via I key vs button
    await pPage.evaluate(() => (document.activeElement)?.blur?.());
    await pPage.keyboard.press('KeyI');
    await wait(200);
    const statsViaIKey = await pPage.evaluate(() => /stats for nerds|độ phân giải/i.test(document.body.innerText));
    if (statsViaIKey) {
      await pPage.keyboard.press('KeyI');
      await wait(150);
    }
    await pPage.locator('button[aria-label="Thống kê kỹ thuật trình phát"]').first().click();
    await wait(250);
    const statsViaBtn = await pPage.evaluate(() => /stats for nerds|độ phân giải/i.test(document.body.innerText));

    // Stream Health gauge
    await pPage.locator('button[aria-label="Thước đo sức khỏe luồng phát"]').first().click();
    await wait(250);
    const healthGaugeVisible = await pPage.evaluate(() => /health|rất tốt|sức khỏe|buffer/i.test(document.body.innerText));
    const sStatsHealth = await saveShot(pPage, '09_desktop_player_stats_health', false);
    report.screenshots.push({ ...sStatsHealth, caption: 'Desktop Player Stats for Nerds & Stream Health' });
    // Close stats/health
    await pPage.locator('button[aria-label="Thống kê kỹ thuật trình phát"]').first().click();
    await pPage.locator('button[aria-label="Thước đo sức khỏe luồng phát"]').first().click();

    // Shortcuts <dialog> via '?' (Shift+Slash) and Escape
    await pPage.evaluate(() => (document.activeElement)?.blur?.());
    await pPage.keyboard.press('Shift+Slash');
    await wait(250);
    const shortcutsDialogOpen = await pPage.evaluate(() => {
      const dlg = document.querySelector('dialog[aria-label="Phím tắt trình phát"]');
      return !!(dlg && dlg.open);
    });
    const sShortcuts = await saveShot(pPage, '10_desktop_player_shortcuts_dialog', false);
    report.screenshots.push({ ...sShortcuts, caption: 'Desktop Player Keyboard Shortcuts Native Dialog' });
    await pPage.keyboard.press('Escape');
    await wait(200);
    const shortcutsClosedEsc = await pPage.evaluate(() => !document.querySelector('dialog[aria-label="Phím tắt trình phát"]'));
    if (!shortcutsClosedEsc) {
      await pPage.locator('button[aria-label="Đóng bảng phím tắt"]').first().click({ timeout: 3000 }).catch(() => {});
      await wait(150);
    }
    console.error('[stage] 3b: Share, Drawer, Reload, Failover, History...');

    // Share timestamp modal
    await pPage.locator('button[aria-label="Chia sẻ phim và tập"]').first().click();
    await wait(200);
    const shareModalCheck = await pPage.evaluate(() => ({
      hasTimestampOption: document.body.innerText.includes('?t='),
      hasCopyLinkOption: document.body.innerText.includes('Sao chép liên kết'),
    }));
    await pPage.keyboard.press('Escape');
    await wait(150);

    // Episode Drawer + Next Episode button
    await wakeControls(pPage);
    const epDrawerBtn = pPage.locator('button[aria-label="Danh sách tập phim"]').first();
    await epDrawerBtn.click();
    await wait(250);
    const epDrawerOpen = await pPage.locator('button[aria-label="Đóng danh sách tập"]').isVisible().catch(() => false);
    await pPage.keyboard.press('Escape');
    await wait(150);

    // Reload button after Audio Boost enabled (verify Web Audio recovers cleanly without InvalidStateError!)
    const consoleCountBeforeReload = report.consoleErrors.length;
    await pPage.locator('button[aria-label="Tải lại trình phát video"]').first().click();
    await wait(1500);
    const reloadRecovery = await pPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v && v.paused) { v.muted = true; v.play().catch(() => {}); }
      return v ? { readyState: v.readyState, error: v.error ? v.error.message : null } : null;
    });
    const reloadAddedConsoleError = report.consoleErrors.length > consoleCountBeforeReload;

    // Next episode button
    await wakeControls(pPage);
    const nextEpBtn = pPage.locator('button[aria-label^="Tập tiếp theo"]').first();
    await nextEpBtn.click();
    await wait(700);
    const navigatedToEp2 = pPage.url().includes('/tap-2');

    // Multi-server failover test: force Server 0 -> 403, navigate to tap-1 (Server 0), verify automatic switch to Server 1!
    forceServer0Fail403 = true;
    await pPage.goto(`${BASE_URL}/xem-phim/audit-local-hls-fixture/tap-1`, { waitUntil: 'domcontentloaded' });
    let failoverResult = null;
    for (let i = 0; i < 24; i++) {
      failoverResult = await pPage.evaluate(() => {
        const statusBanner = document.querySelector('[role="status"]')?.innerText || null;
        const v = document.querySelector('video');
        if (v && v.paused) { v.muted = true; v.play().catch(() => {}); }
        return {
          url: window.location.pathname + window.location.search,
          statusBanner,
          readyState: v?.readyState ?? null,
          videoWidth: v?.videoWidth ?? null,
        };
      });
      if (failoverResult.statusBanner && failoverResult.readyState >= 2) break;
      await wait(300);
    }
    forceServer0Fail403 = false;

    // 3.7 Continue Watching & Watch History verification (using the session that just played 12s!)
    await pPage.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });
    await wait(500);
    const continueWatchingPresent = await pPage.evaluate(() => ({
      hasSection: document.body.innerText.includes('TIẾP TỤC XEM') || document.body.innerText.includes('Tiếp Tục Xem'),
      resumeLink: document.querySelector('a[href*="?t="]')?.getAttribute('href') || null,
    }));

    await pPage.goto(`${BASE_URL}/lich-su`, { waitUntil: 'domcontentloaded' });
    await wait(400);
    const historyDiag = await runUiUxDiagnostics(pPage, 'desktop-history');
    const historyCountBeforeClear = await pPage.locator('main button[aria-label^="Xem tiếp"]').count();
    // Support both native <dialog> confirmation (Phase B WEB-09) and legacy window.confirm
    let nativeDialogUsed = false;
    pPage.once('dialog', async (d) => await d.accept());
    const clearHistBtn = pPage.locator('main button', { hasText: /Xóa tất cả/i }).first();
    if ((await clearHistBtn.count()) > 0) {
      await clearHistBtn.click();
      await wait(300);
      const confirmDlg = pPage.locator('dialog[open]');
      if ((await confirmDlg.count()) > 0) {
        nativeDialogUsed = true;
        await confirmDlg.locator('button', { hasText: /Xóa|Xác nhận/i }).last().click();
        await wait(300);
      }
    }
    const afterClearHistory = await pPage.evaluate(() => ({
      historyLs: localStorage.getItem('bofilm_history'),
      remainingResumeKeys: Object.keys(localStorage).filter((k) => k.startsWith('bofilm_resume_')),
    }));
    afterClearHistory.nativeDialogUsed = nativeDialogUsed;

    report.storefront.continueWatchingAndHistory = {
      continueWatchingPresent,
      historyCountBeforeClear,
      afterClearHistory,
      historyDiagSummary: {
        headingSkips: historyDiag.headingSkips,
        under44Count: historyDiag.under44Count,
        unlabeledCount: historyDiag.unlabeledCount,
        tinyTextCount: historyDiag.tinyTextCount,
        contrastFailCount: historyDiag.contrastFailCount,
      },
    };

    report.videoPlayer.settingsAndAdvanced = {
      tabsCount,
      settingsPopoverBg,
      has1080p,
      has720p,
      hasAuto,
      savedQualityLs,
      autoNextBefore,
      autoNextAfter,
      hasHlsViSub,
      customSubUploaded,
      rateAfter15x,
      pitchBefore,
      pitchAfter,
      audioSaverState,
      nightModeState,
      ambientState,
      boostState,
      eqTested,
      colorFilters: { filterCinema, filterVivid, filterAfterReset, filterWarm },
      persistenceAfterReload,
    };
    report.videoPlayer.modesAndTools = {
      theaterOnViaT,
      theaterOffViaEsc,
      dimmerViaDKey,
      dimmerViaBtn,
      statsViaIKey,
      statsViaBtn,
      healthGaugeVisible,
      shortcutsDialogOpen,
      shortcutsClosedEsc,
      shareModalCheck,
      epDrawerOpen,
      reloadRecovery,
      reloadAddedConsoleError,
      navigatedToEp2,
      failoverResult,
    };

    await pCtx.close();
    await dCtx.close();

    // =========================================================================
    // PART 4: TABLET 768x1024 & MOBILE 390x844 (STOREFRONT + PLAYER + DOUBLE-TAP + ZERO OVERLAP)
    // =========================================================================
    const tCtx = await browser.newContext({ viewport: { width: 768, height: 1024 }, locale: 'vi-VN' });
    const tPage = await tCtx.newPage();
    await tPage.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });
    await wait(1600);
    await tPage.waitForSelector('section[aria-roledescription="carousel"] h1', { timeout: 10000 }).catch(() => {});
    await wait(400);
    const sTablet = await saveShot(tPage, '11_tablet_home_768x1024', false);
    report.screenshots.push({ ...sTablet, caption: 'Tablet 768x1024 Homepage & Header' });
    report.diagnostics.tabletHome = await runUiUxDiagnostics(tPage, 'tablet-home-768x1024');
    await tCtx.close();

    const mCtx = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      isMobile: true,
      locale: 'vi-VN',
    });
    const mPage = await mCtx.newPage();
    mPage.on('console', (m) => {
      if (m.type() === 'error') report.consoleErrors.push(`[mobile] ${m.text().slice(0, 220)}`);
    });
    mPage.on('pageerror', (e) => report.pageErrors.push(`[mobile] ${String(e).slice(0, 240)}`));

    await mPage.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });
    await wait(1600);
    await mPage.waitForSelector('section[aria-roledescription="carousel"] h1', { timeout: 10000 }).catch(() => {});
    await wait(400);
    const sMobileHome = await saveShot(mPage, '12_mobile_home_390x844', false);
    report.screenshots.push({ ...sMobileHome, caption: 'Mobile 390x844 Home & Bottom Nav' });
    report.diagnostics.mobileHome = await runUiUxDiagnostics(mPage, 'mobile-home-390x844');

    // Mobile Bottom Nav: 5 items + Search dialog (verify 16px font-size on input!) + Explore sheet
    const mobileNavCheck = await mPage.evaluate(() => {
      const nav = document.querySelector('nav[aria-label="Điều hướng di động dưới đáy màn hình"]');
      const items = nav ? nav.querySelectorAll('a, button').length : 0;
      return { visible: !!nav && getComputedStyle(nav).display !== 'none', itemCount: items };
    });
    await mPage.locator('nav[aria-label="Điều hướng di động dưới đáy màn hình"] button[aria-label="Tìm kiếm"]').tap();
    await wait(300);
    const mobileSearchFontSize = await mPage.evaluate(() => {
      const inp = document.querySelector('dialog[aria-label="Tìm kiếm phim"] input[type="search"]');
      return inp ? parseFloat(getComputedStyle(inp).fontSize) : null;
    });
    await mPage.locator('dialog button[aria-label="Đóng cửa sổ tìm kiếm"]').tap();
    await wait(200);
    await mPage.locator('nav[aria-label="Điều hướng di động dưới đáy màn hình"] button[aria-label="Khám phá"]').tap();
    await wait(300);
    const mobileExploreOpen = await mPage.evaluate(() => !!document.querySelector('dialog[aria-label="Khám phá danh mục phim"]')?.open);
    await mPage.locator('dialog button[aria-label="Đóng bảng khám phá danh mục"]').tap();
    await wait(200);

    report.storefront.mobileNav = {
      ...mobileNavCheck,
      mobileSearchFontSize,
      mobileSearchIs16px: mobileSearchFontSize !== null && mobileSearchFontSize >= 16,
      mobileExploreOpen,
    };

    // Mobile Watch Player: route fixture -> test Settings bottom sheet overlap with EpisodeSelector + Mobile double-tap seek!
    await mPage.route('**/api/stream/audit-local-hls-fixture/**', async (route) => {
      const u = new URL(route.request().url());
      const suffix = u.pathname
        .replace(/^\/api\/stream\/audit-local-hls-fixture\//, '')
        .replace(/^ep\/\d+\//, '');
      const resp = await new Promise((resolve, reject) => {
        http.get(`${hlsBaseUrl}/${suffix}`, (r) => {
          const chunks = [];
          r.on('data', (c) => chunks.push(c));
          r.on('end', () => resolve({ status: r.statusCode, headers: r.headers, body: Buffer.concat(chunks) }));
        }).on('error', reject);
      });
      await route.fulfill({ status: resp.status, contentType: resp.headers['content-type'] || 'application/octet-stream', body: resp.body });
    });

    console.error('[stage] 4b: Mobile Watch Player & settings sheet...');
    await mPage.goto(`${BASE_URL}/xem-phim/audit-local-hls-fixture/tap-1`, { waitUntil: 'domcontentloaded', timeout: 25000 });
    for (let i = 0; i < 30; i++) {
      let ok = false;
      try {
        ok = await mPage.evaluate(() => {
          const v = document.querySelector('video');
          if (!v) return false;
          if (v.paused) { v.muted = true; v.play().catch(() => {}); }
          return v.readyState >= 2 && v.duration > 10;
        });
      } catch (_) {}
      if (ok) break;
      await wait(250);
    }
    await wait(400);
    report.diagnostics.mobileWatch = await runUiUxDiagnostics(mPage, 'mobile-watch-390x844');
    const sMobileWatch = await saveShot(mPage, '13_mobile_watch_player', false);
    report.screenshots.push({ ...sMobileWatch, caption: 'Mobile 390x844 Watch Player Unclipped Controls' });

    // Mobile double-tap right side of video to seek +10s
    await mPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v) v.currentTime = 5;
    });
    const mBox = await mPage.locator('video').first().boundingBox();
    let mobileDoubleTapWorks = false;
    let mobileTimeAfterDoubleTap = null;
    if (mBox) {
      const tapX = mBox.x + mBox.width * 0.82;
      const tapY = mBox.y + mBox.height * 0.5;
      await mPage.touchscreen.tap(tapX, tapY);
      await wait(90);
      await mPage.touchscreen.tap(tapX, tapY);
      await wait(350);
      mobileTimeAfterDoubleTap = await mPage.evaluate(() => Number((document.querySelector('video')?.currentTime || 0).toFixed(2)));
      mobileDoubleTapWorks = mobileTimeAfterDoubleTap >= 12;
    }

    // Open Mobile Settings bottom sheet & check z-index / overlap against EpisodeSelector
    await mPage.evaluate(() => { const v = document.querySelector('video'); if (v) v.pause(); });
    await wait(250);
    await mPage.locator('button[aria-label="Cài đặt chất lượng và trình phát"]').first().tap();
    await wait(350);
    const sMobileSettings = await saveShot(mPage, '14_mobile_player_settings_sheet', false);
    report.screenshots.push({ ...sMobileSettings, caption: 'Mobile 390x844 Player Settings Sheet' });

    const mobileSettingsLayout = await mPage.evaluate(() => {
      const tablist = document.querySelector('[role="tablist"][aria-label="Nhóm cài đặt trình phát"]');
      const sheet = tablist ? tablist.parentElement : null;
      const sheetRect = sheet ? sheet.getBoundingClientRect() : null;
      const fsBtn = document.querySelector('button[aria-label="Toàn màn hình"]');
      const fsRect = fsBtn ? fsBtn.getBoundingClientRect() : null;
      return {
        sheetVisible: !!sheetRect && sheetRect.height > 100,
        sheetWithinViewport: !!sheetRect && sheetRect.left >= 0 && sheetRect.right <= window.innerWidth + 1 && sheetRect.top >= 0 && sheetRect.bottom <= window.innerHeight + 1,
        sheetZIndex: sheet ? getComputedStyle(sheet).zIndex : null,
        sheetPos: sheet ? getComputedStyle(sheet).position : null,
        fullscreenBtnWithinViewport: !!fsRect && fsRect.right <= window.innerWidth + 1 && fsRect.width >= 44,
      };
    });

    report.videoPlayer.mobile = {
      mobileDoubleTapWorks,
      mobileTimeAfterDoubleTap,
      mobileSettingsLayout,
    };

    await mCtx.close();

    // Verify real DB untouched!
    report.dbShaAfter = {
      moviesDb: sha256File(realMoviesDb),
      film4kDb: sha256File(realFilm4kDb),
    };
    report.dbIntact =
      report.dbShaBefore.moviesDb === report.dbShaAfter.moviesDb &&
      report.dbShaBefore.film4kDb === report.dbShaAfter.film4kDb;

    const outJson = path.join(ARTIFACT_DIR, `telemetry_${PHASE}.json`);
    fs.writeFileSync(outJson, JSON.stringify(report, null, 2));
    console.log(JSON.stringify({ ok: true, outJson, dbIntact: report.dbIntact, consoleErrorCount: report.consoleErrors.length, pageErrorCount: report.pageErrors.length }, null, 2));
  } finally {
    if (browser) {
      await browser.close().catch(() => {});
    }
    if (localHlsServer) {
      await new Promise((r) => localHlsServer.close(r));
    }
    if (backendProc && !backendProc.killed) {
      backendProc.kill('SIGTERM');
      await wait(400);
      if (!backendProc.killed) {
        try { backendProc.kill('SIGKILL'); } catch (_) {}
      }
    }
    for (const p of [TEMP_DB, `${TEMP_DB}-wal`, `${TEMP_DB}-shm`]) {
      try { if (fs.existsSync(p)) fs.unlinkSync(p); } catch (_) {}
    }
    for (const d of [TEMP_PLAYLISTS, TEMP_CWD, TEMP_HLS]) {
      try { fs.rmSync(d, { recursive: true, force: true }); } catch (_) {}
    }
  }
}

main().catch((err) => {
  console.error('AUDIT_FATAL:', err);
  process.exit(1);
});
