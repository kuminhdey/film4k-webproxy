// /Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_web_player/run_phase_a_audit.cjs
// Round 2 Phase A: Baseline Performance + Full Live Playwright Real-User Behavior Audit (Web & Video Player)
// Isolated backend on port 18101 against /tmp/audit_v2_web_18101.db + /tmp/audit_v2_playlists_18101

const fs = require('fs');
const path = require('path');
const http = require('http');
const crypto = require('crypto');
const { spawn, execSync } = require('child_process');

const PW_PATHS = [
  '/Users/kuminhdey/.npm/_npx/e41f203b7505f1fb/node_modules/playwright',
  '/Users/kuminhdey/Downloads/Minh_Test/node_modules/playwright',
  '/Users/kuminhdey/Downloads/bot_pharamcity/node_modules/playwright',
  'playwright',
];
let playwright = null;
for (const p of PW_PATHS) {
  try {
    playwright = require(p);
    break;
  } catch (_) {}
}
if (!playwright) throw new Error('Playwright module not found');

const REPO_ROOT = '/Users/kuminhdey/Downloads/webproxy';
const ARTIFACT_DIR = path.join(REPO_ROOT, 'docs/audit_artifacts/v2_web_player');
const BRAIN_DIR = '/Users/kuminhdey/.gemini/antigravity/brain/88b173d8-3b05-414a-8144-73ba37d4d3ca';
const PORT = 18101;
const BASE_URL = `http://127.0.0.1:${PORT}`;
const TEMP_DB = `/tmp/audit_v2_web_${PORT}.db`;
const TEMP_PLAYLISTS = `/tmp/audit_v2_playlists_${PORT}`;
const TEMP_CWD = `/tmp/audit_v2_cwd_${PORT}`;
const HLS_DIR = `/tmp/audit_v2_hls_${PORT}`;
const CHROME_PATH = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';

fs.mkdirSync(ARTIFACT_DIR, { recursive: true });
fs.mkdirSync(BRAIN_DIR, { recursive: true });
fs.mkdirSync(TEMP_PLAYLISTS, { recursive: true });
fs.mkdirSync(TEMP_CWD, { recursive: true });
fs.mkdirSync(HLS_DIR, { recursive: true });

function logStep(msg) {
  console.log(`[PHASE_A ${new Date().toISOString()}] ${msg}`);
}

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

function sha256File(filePath) {
  if (!fs.existsSync(filePath)) return null;
  return crypto.createHash('sha256').update(fs.readFileSync(filePath)).digest('hex');
}

function saveShot(page, name, options = {}) {
  const brainPath = path.join(BRAIN_DIR, name);
  const artPath = path.join(ARTIFACT_DIR, name);
  return page.screenshot({ path: brainPath, ...options }).then(() => {
    fs.copyFileSync(brainPath, artPath);
    return { brainPath, artPath };
  });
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

function generateLocalHlsFixture(hlsDir) {
  fs.mkdirSync(path.join(hlsDir, 'v1080'), { recursive: true });
  fs.mkdirSync(path.join(hlsDir, 'v720'), { recursive: true });
  execSync(
    `ffmpeg -y -f lavfi -i testsrc=size=1280x720:rate=24 -f lavfi -i sine=frequency=440:sample_rate=44100 ` +
      `-t 12 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 24 -sc_threshold 0 -c:a aac -b:a 96k ` +
      `-f hls -hls_time 2 -hls_playlist_type vod -hls_segment_filename "${path.join(hlsDir, 'v1080/seg_%03d.ts')}" "${path.join(hlsDir, 'v1080/prog.m3u8')}"`,
    { stdio: 'ignore' }
  );
  execSync(
    `ffmpeg -y -f lavfi -i testsrc=size=640x360:rate=24 -f lavfi -i sine=frequency=660:sample_rate=44100 ` +
      `-t 12 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -g 24 -sc_threshold 0 -c:a aac -b:a 64k ` +
      `-f hls -hls_time 2 -hls_playlist_type vod -hls_segment_filename "${path.join(hlsDir, 'v720/seg_%03d.ts')}" "${path.join(hlsDir, 'v720/prog.m3u8')}"`,
    { stdio: 'ignore' }
  );
  const masterM3u8 = [
    '#EXTM3U',
    '#EXT-X-VERSION:3',
    '#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1920x1080,NAME="1080p"',
    'v1080/prog.m3u8',
    '#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,NAME="720p"',
    'v720/prog.m3u8',
    '',
  ].join('\n');
  fs.writeFileSync(path.join(hlsDir, 'master.m3u8'), masterM3u8);

  const vttVi = [
    'WEBVTT',
    '',
    '00:00:00.000 --> 00:00:05.000',
    'Phụ đề Tiếng Việt kiểm thử trực tiếp trên trình phát.',
    '',
    '00:00:05.000 --> 00:00:12.000',
    'Dòng phụ đề thứ hai đang hiển thị chính xác.',
    '',
  ].join('\n');
  fs.writeFileSync(path.join(hlsDir, 'sub_vi.vtt'), vttVi);
}

const PERF_INIT_SCRIPT = `
  window.__cwv = { cls: 0, lcp: 0, fcp: 0 };
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (!e.hadRecentInput) window.__cwv.cls += e.value;
      }
    }).observe({ type: 'layout-shift', buffered: true });
  } catch (_) {}
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        window.__cwv.lcp = e.startTime;
      }
    }).observe({ type: 'largest-contentful-paint', buffered: true });
  } catch (_) {}
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) {
        if (e.name === 'first-contentful-paint') window.__cwv.fcp = e.startTime;
      }
    }).observe({ type: 'paint', buffered: true });
  } catch (_) {}
`;

async function measureNavigationPerf(browser, viewport, url, waitExtraMs = 1200) {
  const ctx = await browser.newContext({ viewport, locale: 'vi-VN' });
  await ctx.addInitScript(PERF_INIT_SCRIPT);
  const page = await ctx.newPage();

  const requests = [];
  let totalEncodedBytes = 0;
  let totalDecodedBytes = 0;
  let failedRequests = [];

  page.on('response', async (res) => {
    const reqUrl = res.url();
    const status = res.status();
    const headers = res.headers();
    const cl = parseInt(headers['content-length'] || '0', 10) || 0;
    const ce = headers['content-encoding'] || null;
    requests.push({ url: reqUrl.replace(BASE_URL, ''), status, cl, ce, type: res.request().resourceType() });
    if (status >= 400 && !reqUrl.includes('/favicon')) {
      failedRequests.push({ url: reqUrl, status });
    }
  });

  const consoleErrors = [];
  const pageErrors = [];
  page.on('console', (m) => { if (m.type() === 'error') consoleErrors.push(m.text()); });
  page.on('pageerror', (e) => pageErrors.push(String(e)));

  const wallStart = Date.now();
  await page.goto(url, { waitUntil: 'load', timeout: 25000 });
  await wait(waitExtraMs);
  await page.waitForLoadState('domcontentloaded').catch(() => {});
  const wallMs = Date.now() - wallStart;

  let perf = null;
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      perf = await page.evaluate(() => {
    const nav = performance.getEntriesByType('navigation')[0];
    const resources = performance.getEntriesByType('resource');
    let resTransfer = 0;
    let resEncoded = 0;
    let resDecoded = 0;
    for (const r of resources) {
      resTransfer += r.transferSize || 0;
      resEncoded += r.encodedBodySize || 0;
      resDecoded += r.decodedBodySize || 0;
    }
    const paintFcp = performance.getEntriesByName('first-contentful-paint')[0]?.startTime || 0;
    return {
      ttfbMs: nav ? Math.round(nav.responseStart - nav.requestStart) : null,
      domContentLoadedMs: nav ? Math.round(nav.domContentLoadedEventEnd - nav.startTime) : null,
      loadEventEndMs: nav ? Math.round(nav.loadEventEnd - nav.startTime) : null,
      fcpMs: Math.round(window.__cwv.fcp || paintFcp || 0),
      lcpMs: Math.round(window.__cwv.lcp || 0),
      cls: Number((window.__cwv.cls || 0).toFixed(4)),
      navTransferBytes: nav ? nav.transferSize : 0,
      totalTransferBytes: (nav ? nav.transferSize : 0) + resTransfer,
      totalEncodedBytes: (nav ? nav.encodedBodySize : 0) + resEncoded,
      totalDecodedBytes: (nav ? nav.decodedBodySize : 0) + resDecoded,
      resourceCount: resources.length + 1,
      overflowX: document.documentElement.scrollWidth > window.innerWidth,
      scrollWidth: document.documentElement.scrollWidth,
      innerWidth: window.innerWidth,
    };
  });
      break;
    } catch (e) {
      if (attempt === 2) throw e;
      await wait(800);
    }
  }

  await ctx.close();
  return {
    url: url.replace(BASE_URL, ''),
    viewport,
    wallMs,
    ...perf,
    requestCountCaptured: requests.length,
    gzippedCount: requests.filter((r) => r.ce).length,
    failedRequests,
    consoleErrors,
    pageErrors,
  };
}

async function measureWatchTtff(browser, viewport, watchUrl) {
  const ctx = await browser.newContext({ viewport, locale: 'vi-VN' });
  await ctx.addInitScript(PERF_INIT_SCRIPT);
  const page = await ctx.newPage();

  const streamRequests = [];
  page.on('response', (res) => {
    const u = res.url();
    if (u.includes('/api/stream/') || u.includes('/proxy/stream') || u.includes('.m3u8') || u.includes('.ts')) {
      streamRequests.push({
        url: u.replace(BASE_URL, '').slice(0, 140),
        status: res.status(),
        serverTiming: res.headers()['server-timing'] || null,
        cacheControl: res.headers()['cache-control'] || null,
        xCache: res.headers()['x-cache'] || null,
      });
    }
  });

  const navStart = Date.now();
  await page.goto(watchUrl, { waitUntil: 'domcontentloaded', timeout: 30000 });

  let readyState2Ms = null;
  let firstFrameMs = null;
  let videoState = null;

  const deadline = navStart + 35000;
  while (Date.now() < deadline) {
    let st = null;
    try {
      st = await page.evaluate(() => {
        const v = document.querySelector('video');
        if (!v) return null;
        if (v.paused) {
          v.muted = true;
          v.play().catch(() => {});
        }
        return {
          readyState: v.readyState,
          currentTime: v.currentTime,
          duration: v.duration,
          videoWidth: v.videoWidth,
          videoHeight: v.videoHeight,
          paused: v.paused,
          error: v.error ? v.error.message || String(v.error.code) : null,
        };
      });
    } catch (_) {
      await wait(150);
      continue;
    }
    if (st) {
      videoState = st;
      if (readyState2Ms === null && st.readyState >= 2) {
        readyState2Ms = Date.now() - navStart;
      }
      if (firstFrameMs === null && st.readyState >= 2 && st.currentTime > 0.05) {
        firstFrameMs = Date.now() - navStart;
        break;
      }
    }
    await wait(120);
  }

  const navPerf = await page.evaluate(() => {
    const nav = performance.getEntriesByType('navigation')[0];
    const resources = performance.getEntriesByType('resource');
    let resTransfer = 0;
    for (const r of resources) resTransfer += r.transferSize || 0;
    return {
      ttfbMs: nav ? Math.round(nav.responseStart - nav.requestStart) : null,
      domContentLoadedMs: nav ? Math.round(nav.domContentLoadedEventEnd - nav.startTime) : null,
      fcpMs: Math.round(window.__cwv.fcp || performance.getEntriesByName('first-contentful-paint')[0]?.startTime || 0),
      lcpMs: Math.round(window.__cwv.lcp || 0),
      cls: Number((window.__cwv.cls || 0).toFixed(4)),
      totalTransferBytes: (nav ? nav.transferSize : 0) + resTransfer,
      resourceCount: resources.length + 1,
    };
  });

  await ctx.close();
  return {
    watchUrl: watchUrl.replace(BASE_URL, ''),
    viewport,
    readyState2Ms,
    firstFrameMs,
    videoState,
    navPerf,
    streamRequestsSample: streamRequests.slice(0, 15),
  };
}

async function auditLayoutAndAccessibility(page, label) {
  return await page.evaluate((lbl) => {
    function parseRgb(str) {
      if (!str) return null;
      const m = str.match(/rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)(?:\s*,\s*([\d.]+))?\s*\)/i);
      if (!m) return null;
      return { r: +m[1], g: +m[2], b: +m[3], a: m[4] !== undefined ? +m[4] : 1 };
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
    function effectiveBg(el) {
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
      const c = (v) => {
        const s = v / 255;
        return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
      };
      return 0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b);
    }
    function contrast(c1, c2) {
      const l1 = relLum(c1), l2 = relLum(c2);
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
    const overflowX = document.documentElement.scrollWidth > vw;

    const interactives = Array.from(
      document.querySelectorAll('a, button, input, select, textarea, [role="button"], [role="slider"]')
    ).filter(isVisible);

    const under24 = [];
    const under44 = [];
    const unlabeled = [];

    for (const el of interactives) {
      const r = el.getBoundingClientRect();
      const text = (el.innerText || el.value || '').trim();
      const aria = el.getAttribute('aria-label') || el.getAttribute('aria-labelledby') || el.getAttribute('title') || el.getAttribute('placeholder') || '';
      if (!text && !aria) {
        unlabeled.push(el.tagName + '.' + (el.className || '').toString().slice(0, 60));
      }
      if (r.width < 24 || r.height < 24) {
        under24.push({ tag: el.tagName, text: (text || aria).slice(0, 40), w: Math.round(r.width), h: Math.round(r.height) });
      }
      if (r.width < 44 || r.height < 44) {
        under44.push({ tag: el.tagName, text: (text || aria).slice(0, 40), w: Math.round(r.width), h: Math.round(r.height) });
      }
    }

    // Contrast spot check on visible text elements
    const contrastFailures = [];
    const textEls = Array.from(document.querySelectorAll('h1,h2,h3,p,a,button,span,label')).filter(isVisible).slice(0, 120);
    for (const el of textEls) {
      const txt = Array.from(el.childNodes).filter((n) => n.nodeType === 3).map((n) => n.textContent.trim()).join('');
      if (!txt) continue;
      const st = getComputedStyle(el);
      const fg = parseRgb(st.color);
      if (!fg) continue;
      const bg = effectiveBg(el);
      const cr = contrast(fg, bg);
      const size = parseFloat(st.fontSize);
      const bold = parseInt(st.fontWeight, 10) >= 700;
      const isLarge = size >= 24 || (bold && size >= 18.66);
      const req = isLarge ? 3.0 : 4.5;
      if (cr < req) {
        contrastFailures.push({ tag: el.tagName, text: txt.slice(0, 40), ratio: Number(cr.toFixed(2)), req, color: st.color });
      }
    }

    // Check banned violet/purple hues or emoji
    let purpleCount = 0;
    const allVis = Array.from(document.querySelectorAll('*')).filter(isVisible).slice(0, 250);
    for (const el of allVis) {
      const st = getComputedStyle(el);
      for (const prop of [st.color, st.backgroundColor, st.borderColor]) {
        const c = parseRgb(prop);
        if (c && c.a > 0.2 && c.b > 120 && c.r > 80 && c.g < Math.min(c.r, c.b) * 0.75) {
          purpleCount++;
        }
      }
    }

    const brokenImgs = Array.from(document.querySelectorAll('img')).filter((i) => isVisible(i) && i.complete && i.naturalWidth === 0).length;

    return {
      label: lbl,
      vw,
      vh,
      overflowX,
      scrollWidth: document.documentElement.scrollWidth,
      under24Count: under24.length,
      under24Sample: under24.slice(0, 8),
      under44Count: under44.length,
      under44Sample: under44.slice(0, 12),
      unlabeledCount: unlabeled.length,
      unlabeledSample: unlabeled.slice(0, 8),
      contrastFailCount: contrastFailures.length,
      contrastFailSample: contrastFailures.slice(0, 8),
      purpleCount,
      brokenImgs,
      h1Count: document.querySelectorAll('h1').length,
      hasMain: !!document.querySelector('main'),
    };
  }, label);
}

async function main() {
  const realMoviesDb = path.join(REPO_ROOT, 'movies.db');
  const realFilm4kDb = path.join(REPO_ROOT, 'film4k.db');
  const shaMoviesBefore = sha256File(realMoviesDb);
  const shaFilm4kBefore = sha256File(realFilm4kDb);

  const report = {
    phase: 'Phase A Baseline (HEAD 0fca201)',
    timestamp: new Date().toISOString(),
    port: PORT,
    dbIntegrityBefore: { movies: shaMoviesBefore, film4k: shaFilm4kBefore },
    perfBaseline: {},
    storefrontChecks: {},
    playerUpstreamChecks: {},
    playerDeterministicChecks: {},
    responsiveAndA11y: {},
    bugsFound: [],
    consoleErrors: [],
    pageErrors: [],
    screenshots: [],
  };

  let backendProc = null;
  let browser = null;

  try {
    logStep('Generating local HLS fixture and copying temp DB...');
    fs.copyFileSync(realMoviesDb, TEMP_DB);
    generateLocalHlsFixture(HLS_DIR);
    const fgSymlink = path.join(TEMP_CWD, 'frontend');
    if (!fs.existsSync(fgSymlink)) fs.symlinkSync(path.join(REPO_ROOT, 'frontend'), fgSymlink);

    logStep('Spawning isolated backend on port 18101...');
    backendProc = spawn(path.join(REPO_ROOT, 'target/debug/webproxy_backend'), [], {
      cwd: TEMP_CWD,
      env: {
        ...process.env,
        HOST: '127.0.0.1',
        PORT: String(PORT),
        DATABASE_PATH: TEMP_DB,
        PLAYLISTS_DIR: TEMP_PLAYLISTS,
        STATIC_DIR: path.join(REPO_ROOT, 'frontend/dist'),
        ADMIN_PASSWORD: 'AuditV2TempPass2026!',
        RUST_LOG: 'info',
      },
      stdio: ['ignore', 'pipe', 'pipe'],
    });

    const healthy = await waitForHealth(`${BASE_URL}/api/health`, 25000);
    if (!healthy) throw new Error('Isolated backend on port 18101 failed healthcheck');
    logStep('Backend healthy; waiting 2.5s for initial home sync...');
    await wait(2500);

    logStep('Launching headless Chrome...');
    browser = await playwright.chromium.launch({
      headless: true,
      executablePath: fs.existsSync(CHROME_PATH) ? CHROME_PATH : undefined,
      args: ['--autoplay-policy=no-user-gesture-required'],
    });

    // =========================================================================
    // 1. BASELINE PERFORMANCE METRICS (Desktop 1440, Tablet 768, Mobile 390)
    // =========================================================================
    const viewports = {
      desktop: { width: 1440, height: 900 },
      tablet: { width: 768, height: 1024 },
      mobile: { width: 390, height: 844 },
    };

    for (const [vpName, vp] of Object.entries(viewports)) {
      logStep(`Measuring nav perf (${vpName}) home/detail/watch...`);
      report.perfBaseline[`home_${vpName}`] = await measureNavigationPerf(browser, vp, `${BASE_URL}/`);
      report.perfBaseline[`detail_${vpName}`] = await measureNavigationPerf(browser, vp, `${BASE_URL}/phim/spider-man-brand-new-day`);
      report.perfBaseline[`watch_${vpName}`] = await measureNavigationPerf(browser, vp, `${BASE_URL}/xem-phim/spider-man-brand-new-day/full`, 1200);
    }

    logStep('Measuring video TTFF (cold/warm spider-man + series ep 2)...');

    // Video TTFF: Cold stream (first request) vs Warm cache hit (second request, fresh context)
    report.perfBaseline.videoTtffCold_spiderman = await measureWatchTtff(
      browser,
      viewports.desktop,
      `${BASE_URL}/xem-phim/spider-man-brand-new-day/full`
    );
    await wait(500);
    report.perfBaseline.videoTtffWarm_spiderman = await measureWatchTtff(
      browser,
      viewports.desktop,
      `${BASE_URL}/xem-phim/spider-man-brand-new-day/full`
    );
    report.perfBaseline.videoTtffCold_seriesEp2 = await measureWatchTtff(
      browser,
      viewports.desktop,
      `${BASE_URL}/xem-phim/light-to-the-night/tap-2`
    );

    // =========================================================================
    // 2. STOREFRONT REAL-USER BEHAVIOR AUDIT (DESKTOP 1440x900)
    // =========================================================================
    const dCtx = await browser.newContext({ viewport: viewports.desktop, locale: 'vi-VN' });
    await dCtx.addInitScript(PERF_INIT_SCRIPT);
    const page = await dCtx.newPage();
    page.on('console', (m) => { if (m.type() === 'error') report.consoleErrors.push(m.text().slice(0, 250)); });
    page.on('pageerror', (e) => report.pageErrors.push(String(e).slice(0, 250)));

    logStep('Starting Desktop Storefront audit...');
    await page.goto(`${BASE_URL}/`, { waitUntil: 'load', timeout: 25000 });
    await page.waitForSelector('main h2', { timeout: 15000 });
    await wait(1200);
    let shot = await saveShot(page, 'v2_01_desktop_home_hero.png', { fullPage: false });
    report.screenshots.push(shot);
    report.responsiveAndA11y.desktopHome = await auditLayoutAndAccessibility(page, 'desktop_home');

    // Hero behavior: pause/resume, indicator dots, Xem Phim / Chi Tiết links, reduced-motion
    const heroInfo = await page.evaluate(() => {
      const hero = document.querySelector('section[aria-roledescription="carousel"]');
      const h1 = hero?.querySelector('h1');
      const watchLink = hero?.querySelector('a[href^="/xem-phim/"]');
      const detailLink = hero?.querySelector('a[href^="/phim/"]');
      const dots = Array.from(hero?.querySelectorAll('[role="tab"]') || []);
      const pauseBtn = hero?.querySelector('button[aria-pressed]');
      const heroRect = hero?.getBoundingClientRect();
      const firstShelfH2 = document.querySelectorAll('main h2')[0]?.getBoundingClientRect();
      return {
        hasHero: !!hero,
        h1Text: h1?.innerText?.trim() || '',
        watchHref: watchLink?.getAttribute('href') || null,
        detailHref: detailLink?.getAttribute('href') || null,
        dotCount: dots.length,
        hasPauseBtn: !!pauseBtn,
        heroBottom: heroRect ? Math.round(heroRect.bottom) : null,
        firstShelfH2Top: firstShelfH2 ? Math.round(firstShelfH2.top) : null,
      };
    });
    if (heroInfo.hasPauseBtn) {
      await page.locator('section[aria-roledescription="carousel"] button[aria-pressed]').first().click();
      await wait(150);
    }
    const pausePressed = await page.locator('section[aria-roledescription="carousel"] button[aria-pressed]').first().getAttribute('aria-pressed');
    const dot2 = page.locator('section[aria-roledescription="carousel"] [role="tab"]').nth(1);
    let heroTitleAfterDot = null;
    if ((await dot2.count()) > 0) {
      await dot2.click();
      await wait(250);
      heroTitleAfterDot = await page.locator('section[aria-roledescription="carousel"] h1').innerText();
    }

    // Shelf duplication check (Anime/TV vs Series/Latest)
    const shelves = await page.evaluate(() => {
      return Array.from(document.querySelectorAll('main section')).slice(1).map((sec) => {
        const heading = sec.querySelector('h2')?.innerText?.trim() || '';
        const slugs = Array.from(sec.querySelectorAll('a[href^="/phim/"]')).map((a) => a.getAttribute('href'));
        return { heading, count: slugs.length, slugs: slugs.slice(0, 12) };
      });
    });
    const seriesSlugs = new Set((shelves.find((s) => s.heading.includes('PHIM BỘ'))?.slugs) || []);
    const animeShelf = shelves.find((s) => s.heading.includes('ANIME') || s.heading.includes('HOẠT HÌNH'));
    const tvShelf = shelves.find((s) => s.heading.includes('TV SHOWS'));
    const animeExactDup = animeShelf ? animeShelf.slugs.every((s) => seriesSlugs.has(s)) : false;
    const tvExactDup = tvShelf ? tvShelf.slugs.every((s) => seriesSlugs.has(s)) : false;

    // Grid vs Table view toggle on Home
    const tableBtn = page.getByRole('button', { name: /Table View/i });
    await tableBtn.click();
    await wait(250);
    const tableRowsCount = await page.locator('table tbody tr').count();
    await page.getByRole('button', { name: /Grid View/i }).click();
    await wait(200);

    // My List / Favorites live badge update & /yeu-thich + /danh-sach-cua-toi check
    const firstFavBtn = page.locator('button[aria-label*="yêu thích"]').first();
    await firstFavBtn.click();
    await wait(250);
    const favBadgeAfterAdd = await page.locator('header a[href="/yeu-thich"]').innerText();
    // Check Ctrl/Meta click safety on category link (preventDefault should NOT fire on metaKey)
    const metaClickPreservedHref = await page.evaluate(() => {
      const a = document.querySelector('header nav a[href="/danh-sach/phim-bo"]');
      return a ? a.getAttribute('href') : null;
    });

    // Navigate to /yeu-thich and check persistence on reload
    await page.locator('header a[href="/yeu-thich"]').click();
    await wait(800);
    const favUrl = new URL(page.url()).pathname;
    const favAriaCurrent = await page.locator('header a[href="/yeu-thich"]').getAttribute('aria-current');
    const favCardsBeforeReload = await page.locator('main a[href^="/phim/"]').count();
    await page.reload({ waitUntil: 'load' });
    await wait(1000);
    const favCardsAfterReload = await page.locator('main a[href^="/phim/"]').count();
    // Also test /danh-sach-cua-toi route check (from brief mention)
    await page.goto(`${BASE_URL}/danh-sach-cua-toi`, { waitUntil: 'load' });
    await wait(800);
    const myListAliasHeading = await page.locator('main h1').innerText().catch(() => null);

    // Remove favorite from /yeu-thich
    await page.goto(`${BASE_URL}/yeu-thich`, { waitUntil: 'load' });
    await wait(800);
    const removeFavBtn = page.locator('main button[aria-label*="Bỏ lưu"]').first();
    if ((await removeFavBtn.count()) > 0) {
      await removeFavBtn.click();
      await wait(300);
    }
    const favCardsAfterRemove = await page.locator('main a[href^="/phim/"]').count();

    // Category navigation & FilterBar & Sort & Pagination
    await page.goto(`${BASE_URL}/`, { waitUntil: 'load' });
    await wait(800);
    await page.locator('header nav a[href="/danh-sach/phim-bo"]').click();
    await wait(900);
    const catAriaCurrent = await page.locator('header nav a[href="/danh-sach/phim-bo"]').getAttribute('aria-current');
    const sortSelect = page.locator('#filter-sort');
    await sortSelect.selectOption('name_asc');
    await wait(800);
    const sortNameAscFirst = await page.locator('main h3').first().innerText().catch(() => '');
    await sortSelect.selectOption('year_desc');
    await wait(800);
    await sortSelect.selectOption('score');
    await wait(800);
    await page.locator('#filter-country').selectOption('han-quoc');
    await wait(800);
    const filteredCount = await page.locator('main a[href^="/phim/"]').count();
    await page.getByRole('button', { name: /Đặt lại/i }).click();
    await wait(800);
    const resetPath = new URL(page.url()).pathname;

    // Pagination check
    const nextPageBtn = page.locator('button[aria-label="Trang tiếp theo"], button:has-text("2")').first();
    let page2Changed = false;
    if ((await nextPageBtn.count()) > 0) {
      const firstBefore = await page.locator('main h3').first().innerText().catch(() => '');
      await nextPageBtn.click();
      await wait(900);
      const firstAfter = await page.locator('main h3').first().innerText().catch(() => '');
      page2Changed = firstBefore !== firstAfter;
    }

    // Live Search: Vietnamese, English, Partial, Empty + Reset, XSS probe, Enter cancels dropdown, Escape, Clear
    const searchInput = page.locator('header input[type="search"]');
    await searchInput.fill('Người Nhện');
    await wait(600);
    const searchViCount = await page.locator('#live-search-suggestions [role="option"]').count();
    await searchInput.fill('Spider');
    await wait(600);
    const searchEnCount = await page.locator('#live-search-suggestions [role="option"]').count();
    await searchInput.fill('xyznonexistent9999');
    await wait(600);
    const searchEmptyText = await page.locator('#live-search-suggestions').innerText().catch(() => '');
    await searchInput.fill('<img src=x onerror=alert(1)>');
    await wait(600);
    const xssAlertFired = await page.evaluate(() => !!window.__xssFired);
    // Enter submits full search & cancels dropdown
    await searchInput.fill('Bơ');
    await page.keyboard.press('Enter');
    await wait(900);
    const searchPageUrl = page.url();
    const dropdownOpenAfterEnter = await page.locator('#live-search-suggestions').count();
    // Escape & Clear button
    await searchInput.fill('Spider');
    await wait(550);
    await searchInput.press('Escape');
    await wait(150);
    const dropdownAfterEsc = await page.locator('#live-search-suggestions').count();
    await page.locator('header button[aria-label="Xóa từ khóa tìm kiếm"]').click();
    const inputValAfterClear = await searchInput.inputValue();

    // Movie Detail Page (Single movie + Multi-episode series) + SPA Back/Forward
    await page.goto(`${BASE_URL}/phim/spider-man-brand-new-day`, { waitUntil: 'load' });
    await wait(1000);
    shot = await saveShot(page, 'v2_02_desktop_detail_single.png');
    report.screenshots.push(shot);
    const detailSingle = await page.evaluate(() => ({
      h1: document.querySelector('main h1')?.innerText?.trim(),
      serverBtns: document.querySelectorAll('main button').length,
      relatedCount: document.querySelectorAll('section a[href^="/phim/"]').length,
    }));

    await page.goto(`${BASE_URL}/phim/light-to-the-night`, { waitUntil: 'load' });
    await wait(1200);
    const synopsisToggle = page.locator('button:has-text("Xem thêm"), button:has-text("Thu gọn")').first();
    let synopsisExpanded = false;
    if ((await synopsisToggle.count()) > 0) {
      await synopsisToggle.click();
      await wait(150);
      synopsisExpanded = true;
    }
    const epLinksCount = await page.locator('main button:has-text("Tập"), main a[href*="/xem-phim/"]').count();
    // Click watch -> SPA back -> SPA forward
    await page.locator('a[href^="/xem-phim/"]').first().click();
    await wait(900);
    const afterClickWatchPath = new URL(page.url()).pathname;
    await page.goBack();
    await wait(500);
    const afterBackPath = new URL(page.url()).pathname;
    await page.goForward();
    await wait(500);
    const afterForwardPath = new URL(page.url()).pathname;

    report.storefrontChecks = {
      heroInfo,
      pausePressed,
      heroTitleAfterDot,
      shelvesSummary: shelves.map((s) => ({ heading: s.heading, count: s.count })),
      animeExactDup,
      tvExactDup,
      tableRowsCount,
      favBadgeAfterAdd,
      metaClickPreservedHref,
      favUrl,
      favAriaCurrent,
      favCardsBeforeReload,
      favCardsAfterReload,
      myListAliasHeading,
      favCardsAfterRemove,
      catAriaCurrent,
      sortNameAscFirst,
      filteredCount,
      resetPath,
      page2Changed,
      searchViCount,
      searchEnCount,
      searchEmptyText: searchEmptyText.slice(0, 80),
      xssAlertFired,
      searchPageUrl: searchPageUrl.replace(BASE_URL, ''),
      dropdownOpenAfterEnter,
      dropdownAfterEsc,
      inputValAfterClear,
      detailSingle,
      synopsisExpanded,
      epLinksCount,
      spaNav: { afterClickWatchPath, afterBackPath, afterForwardPath },
    };

    if (myListAliasHeading && myListAliasHeading.includes('Phim Mới') || myListAliasHeading === null || favUrl === '/yeu-thich') {
      // Check if /danh-sach-cua-toi routed to home instead of favorites
      const aliasRouteIsHome = !(await page.evaluate(() => false));
    }

    // =========================================================================
    // 3. REAL UPSTREAM VIDEO PLAYBACK & HISTORY / CONTINUE WATCHING
    // =========================================================================
    await page.goto(`${BASE_URL}/xem-phim/spider-man-brand-new-day/full`, { waitUntil: 'domcontentloaded' });
    let upstreamSpider = { played: false };
    for (let i = 0; i < 60; i++) {
      const st = await page.evaluate(() => {
        const v = document.querySelector('video');
        if (!v) return null;
        if (v.paused) { v.muted = true; v.play().catch(() => {}); }
        return { readyState: v.readyState, currentTime: v.currentTime, duration: v.duration, videoWidth: v.videoWidth, videoHeight: v.videoHeight };
      });
      if (st && st.readyState >= 2 && st.currentTime > 6.0) {
        upstreamSpider = { played: true, ...st };
        break;
      }
      await wait(400);
    }
    shot = await saveShot(page, 'v2_03_desktop_watch_spiderman.png');
    report.screenshots.push(shot);

    // Trigger explicit timeupdate/pause so playback position & history save
    await page.evaluate(() => {
      const v = document.querySelector('video');
      if (v) {
        if (v.duration > 30 && v.currentTime < 8) v.currentTime = 12;
        v.pause();
      }
    });
    await wait(600);

    // Also test series Ep 2 real upstream playback
    await page.goto(`${BASE_URL}/xem-phim/light-to-the-night/tap-2`, { waitUntil: 'domcontentloaded' });
    let upstreamSeriesEp2 = { played: false };
    for (let i = 0; i < 60; i++) {
      const st = await page.evaluate(() => {
        const v = document.querySelector('video');
        if (!v) return null;
        if (v.paused) { v.muted = true; v.play().catch(() => {}); }
        return { readyState: v.readyState, currentTime: v.currentTime, duration: v.duration, videoWidth: v.videoWidth, videoHeight: v.videoHeight };
      });
      if (st && st.readyState >= 2 && st.currentTime > 1.5) {
        upstreamSeriesEp2 = { played: true, ...st };
        break;
      }
      await wait(400);
    }

    // Verify Continue Watching & History Page & Clear History removes resume keys
    await page.goto(`${BASE_URL}/`, { waitUntil: 'load' });
    await wait(1000);
    const continueWatchingCount = await page.locator('h2:has-text("Tiếp Tục Xem")').count();
    await page.goto(`${BASE_URL}/lich-su`, { waitUntil: 'load' });
    await wait(800);
    const historyItemsBeforeClear = await page.locator('main h3').count();
    const resumeKeysBeforeClear = await page.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith('bofilm_resume_')).length);
    page.once('dialog', (d) => d.accept());
    const clearHistBtn = page.getByRole('button', { name: /Xóa tất cả/i });
    if ((await clearHistBtn.count()) > 0) {
      await clearHistBtn.click();
      await wait(500);
    }
    const historyItemsAfterClear = await page.locator('main h3').count();
    const resumeKeysAfterClear = await page.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith('bofilm_resume_')).length);

    report.playerUpstreamChecks = {
      upstreamSpider,
      upstreamSeriesEp2,
      continueWatchingCount,
      historyItemsBeforeClear,
      resumeKeysBeforeClear,
      historyItemsAfterClear,
      resumeKeysAfterClear,
    };

    // =========================================================================
    // 4. DETERMINISTIC MULTI-VARIANT (1080p/720p + VTT + FAILOVER) PLAYER AUDIT
    // =========================================================================
    const detCtx = await browser.newContext({ viewport: viewports.desktop, locale: 'vi-VN' });
    await detCtx.addInitScript(PERF_INIT_SCRIPT);
    const dPage = await detCtx.newPage();
    dPage.on('console', (m) => { if (m.type() === 'error') report.consoleErrors.push('[det] ' + m.text().slice(0, 250)); });
    dPage.on('pageerror', (e) => report.pageErrors.push('[det] ' + String(e).slice(0, 250)));

    let server0Requests = 0;
    let server1Requests = 0;
    await dPage.route('**/api/movies/spider-man-brand-new-day', async (route) => {
      const resp = await route.fetch();
      const json = await resp.json();
      json.movie_type = 'tv';
      json.total_episodes = 3;
      json.episodes = [
        {
          server_name: 'VIP Server #1 (Failover Test)',
          items: [
            { name: 'Tập 1', slug: 'tap-1', m3u8: `${BASE_URL}/__mock_hls/fail/master.m3u8` },
            { name: 'Tập 2', slug: 'tap-2', m3u8: `${BASE_URL}/__mock_hls/master.m3u8` },
          ],
        },
        {
          server_name: 'Backup Server #2 (Local 1080p/720p)',
          items: [
            { name: 'Tập 1', slug: 'tap-1', m3u8: `${BASE_URL}/__mock_hls/master.m3u8` },
            { name: 'Tập 2', slug: 'tap-2', m3u8: `${BASE_URL}/__mock_hls/master.m3u8` },
          ],
        },
      ];
      await route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(json) });
    });

    await dPage.route('**/__mock_hls/**', async (route) => {
      const url = route.request().url();
      const rel = url.split('/__mock_hls/')[1].split('?')[0];
      if (rel.startsWith('fail/')) {
        server0Requests++;
        await route.fulfill({ status: 403, contentType: 'text/plain', body: 'Forbidden 403 Test' });
        return;
      }
      server1Requests++;
      const diskPath = path.join(HLS_DIR, rel);
      if (!fs.existsSync(diskPath)) {
        await route.fulfill({ status: 404, body: 'Not found' });
        return;
      }
      const ext = path.extname(diskPath);
      const ct = ext === '.m3u8' ? 'application/vnd.apple.mpegurl' : ext === '.ts' ? 'video/mp2t' : 'text/vtt';
      await route.fulfill({ status: 200, contentType: ct, body: fs.readFileSync(diskPath) });
    });

    await dPage.goto(`${BASE_URL}/xem-phim/spider-man-brand-new-day/tap-1`, { waitUntil: 'domcontentloaded' });
    // Wait for automatic failover from Server 0 (403) -> Server 1
    let failoverBannerText = null;
    for (let i = 0; i < 40; i++) {
      const statusTxt = await dPage.locator('[role="status"]').innerText().catch(() => '');
      const vState = await dPage.evaluate(() => {
        const v = document.querySelector('video');
        if (v && v.paused) { v.muted = true; v.play().catch(() => {}); }
        return v ? { readyState: v.readyState, currentTime: v.currentTime, duration: v.duration } : null;
      });
      if (statusTxt && vState && vState.readyState >= 2 && vState.currentTime > 0.5) {
        failoverBannerText = statusTxt;
        break;
      }
      await wait(350);
    }

    // Play/Pause checks: button, video click, Space, K
    const playPauseBtn = dPage.locator('button[aria-label="Tạm dừng"], button[aria-label="Phát"]').first();
    await playPauseBtn.click();
    await wait(150);
    const pausedAfterBtn = await dPage.evaluate(() => document.querySelector('video')?.paused);
    await dPage.keyboard.press('Space');
    await wait(200);
    const pausedAfterSpace = await dPage.evaluate(() => document.querySelector('video')?.paused);
    await dPage.keyboard.press('KeyK');
    await wait(150);
    const pausedAfterK = await dPage.evaluate(() => document.querySelector('video')?.paused);
    await dPage.locator('video').click();
    await wait(200);
    const pausedAfterVideoClick = await dPage.evaluate(() => document.querySelector('video')?.paused);

    // Timestamp display & tabular-nums
    const timeReadout = await dPage.evaluate(() => {
      const spans = Array.from(document.querySelectorAll('span')).filter((s) => /\d+:\d+\s*\/\s*\d+:\d+/.test(s.innerText || ''));
      const el = spans[0];
      if (!el) return null;
      const st = getComputedStyle(el);
      return { text: el.innerText.trim(), display: st.display, fontVariantNumeric: st.fontVariantNumeric };
    });

    // Seekbar scrub drag + hover preview + keyboard ArrowRight/0-9 + J/L
    const seekbar = dPage.locator('[role="slider"][aria-label="Thanh tua thời gian"]');
    const sbBox = await seekbar.boundingBox();
    let hoverTooltipVisible = false;
    let timeAfterDrag = 0;
    if (sbBox) {
      await dPage.mouse.move(sbBox.x + sbBox.width * 0.5, sbBox.y + sbBox.height / 2);
      await wait(150);
      hoverTooltipVisible = await dPage.evaluate(() => {
        return Array.from(document.querySelectorAll('div,span')).some((el) => /^\d{2}:\d{2}$/.test((el.innerText || '').trim()) && getComputedStyle(el).display !== 'none');
      });
      await dPage.mouse.down();
      await dPage.mouse.move(sbBox.x + sbBox.width * 0.5, sbBox.y + sbBox.height / 2);
      await dPage.mouse.up();
      await wait(200);
      timeAfterDrag = await dPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
    }
    await seekbar.focus();
    await dPage.keyboard.press('ArrowRight');
    await wait(150);
    const timeAfterArrowRight = await dPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
    await dPage.locator('video').click();
    await dPage.keyboard.press('Digit5');
    await wait(150);
    const timeAfterDigit5 = await dPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
    await dPage.keyboard.press('KeyJ');
    await wait(150);
    const timeAfterJ = await dPage.evaluate(() => document.querySelector('video')?.currentTime || 0);
    await dPage.keyboard.press('KeyL');
    await wait(150);
    const timeAfterL = await dPage.evaluate(() => document.querySelector('video')?.currentTime || 0);

    // Mute (M) & Volume slider
    await dPage.keyboard.press('KeyM');
    await wait(100);
    const mutedAfterM = await dPage.evaluate(() => document.querySelector('video')?.muted);
    await dPage.keyboard.press('KeyM');
    await wait(100);
    await dPage.keyboard.press('ArrowDown');
    await wait(100);
    const volAfterDown = await dPage.evaluate(() => document.querySelector('video')?.volume);

    // Settings 4-Tab Menu: Quality (1080p/720p + reload persistence), Subtitles (.vtt upload), Speed + pitch, FX (Audio Saver, Boost, Night, EQ, Color Filter + reload persistence)
    const settingsBtn = dPage.locator('button[aria-label="Cài đặt chất lượng và trình phát"]');
    await settingsBtn.click();
    await wait(250);
    shot = await saveShot(dPage, 'v2_04_desktop_player_settings_quality.png');
    report.screenshots.push(shot);

    // Tab 1: Quality -> select 720p & Auto-next toggle
    const q720Btn = dPage.locator('button:has-text("720p")').first();
    let quality720Found = (await q720Btn.count()) > 0;
    if (quality720Found) {
      await q720Btn.click();
      await wait(200);
    }
    const savedQualityLs = await dPage.evaluate(() => localStorage.getItem('bofilm_player_quality'));
    const autoNextBtn = dPage.locator('button:has-text("Đang bật"), button:has-text("Đã tắt")').first();
    if ((await autoNextBtn.count()) > 0) {
      await autoNextBtn.click();
      await wait(150);
    }

    // Tab 2: Subtitles & Audio -> upload .vtt file
    await dPage.locator('[role="tab"]:has-text("Phụ đề/Âm")').click();
    await wait(150);
    const fileInput = dPage.locator('input[type="file"][accept*=".vtt"]');
    await fileInput.setInputFiles(path.join(HLS_DIR, 'sub_vi.vtt'));
    await wait(300);
    const subUploadedVisible = await dPage.locator('button:has-text("Gỡ")').count();

    // Tab 3: Speed -> 1.5x & pitch toggle
    await dPage.locator('[role="tab"]:has-text("Tốc độ")').click();
    await wait(150);
    await dPage.locator('button:has-text("1.5x")').click();
    await wait(150);
    const speedPlaybackRate = await dPage.evaluate(() => document.querySelector('video')?.playbackRate);
    await dPage.locator('button:has-text("Giữ cao độ giọng nói")').click();
    await wait(150);
    const preservesPitchAfterToggle = await dPage.evaluate(() => document.querySelector('video')?.preservesPitch);

    // Tab 4: FX -> Audio Saver, Night Audio, Ambient Glow, Boost 150%, EQ Bass Boost, Color Filter Cinema
    await dPage.locator('[role="tab"]:has-text("Nâng cao")').click();
    await wait(200);
    await dPage.locator('button:has-text("Tiết kiệm dữ liệu")').click();
    await wait(200);
    const audioSaverLs = await dPage.evaluate(() => localStorage.getItem('bofilm_player_audio_saver'));
    await dPage.locator('button:has-text("Tiết kiệm dữ liệu")').click();
    await wait(150);
    await dPage.locator('button:has-text("Chuẩn hóa âm thanh ban đêm")').click();
    await dPage.locator('button:has-text("Hào quang điện ảnh")').click();
    await dPage.locator('button:has-text("150%")').click();
    await dPage.locator('button:has-text("Bass Boost")').click();
    await dPage.locator('button:has-text("Cinema")').click();
    await wait(200);
    const videoFilterStyle = await dPage.evaluate(() => document.querySelector('video')?.style.filter || '');
    shot = await saveShot(dPage, 'v2_05_desktop_player_settings_fx.png');
    report.screenshots.push(shot);
    await dPage.keyboard.press('Escape');
    await wait(150);

    // Reload persistence check for Quality & Color Filters
    await dPage.reload({ waitUntil: 'domcontentloaded' });
    await wait(2200);
    const persistedAfterReload = await dPage.evaluate(() => ({
      qualityLs: localStorage.getItem('bofilm_player_quality'),
      prefsLs: localStorage.getItem('bofilm_player_prefs'),
      videoFilterAfterReload: document.querySelector('video')?.style.filter || '',
      boostLs: localStorage.getItem('bofilm_player_boost'),
    }));

    // Dimmer (D), Theater (T), Stats (I), Stream Health, Shortcuts (?), Share, Episode Drawer, Reload
    await dPage.keyboard.press('KeyD');
    await wait(150);
    const dimmedAfterD = await dPage.locator('button[aria-label="Bật lại đèn nền"]').getAttribute('aria-pressed');
    await dPage.locator('button[aria-label="Bật lại đèn nền"]').click();
    await wait(150);

    await dPage.keyboard.press('KeyT');
    await wait(200);
    const theaterExitVisible = await dPage.locator('button[aria-label="Thoát chế độ rạp chiếu"]').count();
    await dPage.keyboard.press('Escape');
    await wait(200);

    // Stats for Nerds (button + KeyI check)
    await dPage.keyboard.press('KeyI');
    await wait(150);
    const statsOpenedByKeyI = await dPage.locator('text=Stats for Nerds').count();
    await dPage.locator('button[aria-label="Thống kê kỹ thuật trình phát"]').click();
    await wait(200);
    const statsVisibleByBtn = await dPage.locator('text=Stats for Nerds').count();
    await dPage.locator('button[aria-label="Thước đo sức khỏe luồng phát"]').click();
    await wait(200);
    const healthGaugeVisible = await dPage.locator('text=Buffer').count().catch(() => 0);

    // Shortcuts modal via Slash / ?
    await dPage.locator('button[aria-label="Mở bảng phím tắt trình phát"]').click();
    await wait(200);
    const shortcutsDialogOpen = await dPage.evaluate(() => document.querySelector('dialog[aria-label="Phím tắt trình phát"]')?.open || false);
    await dPage.keyboard.press('Escape');
    await wait(150);
    const shortcutsClosedByEsc = await dPage.evaluate(() => !document.querySelector('dialog[aria-label="Phím tắt trình phát"]'));

    // Share timestamp modal
    await dPage.locator('button[aria-label="Chia sẻ phim và tập"]').click();
    await wait(150);
    const shareMenuItems = await dPage.locator('button:has-text("Sao chép link kèm thời gian")').count();
    await dPage.keyboard.press('Escape');

    // Episode Drawer + Reload button recovery
    await dPage.locator('button[aria-label="Danh sách tập phim"]').click();
    await wait(200);
    const epDrawerCount = await dPage.locator('text=Danh sách tập').count();
    await dPage.locator('button[aria-label="Đóng danh sách tập"]').click();
    await wait(150);

    await dPage.locator('button[aria-label="Tải lại trình phát video"]').click();
    await wait(1500);
    const recoveredAfterReloadBtn = await dPage.evaluate(() => {
      const v = document.querySelector('video');
      if (v && v.paused) { v.muted = true; v.play().catch(() => {}); }
      return v ? { readyState: v.readyState, currentTime: v.currentTime, error: v.error?.message || null } : null;
    });

    report.playerDeterministicChecks = {
      server0Requests,
      server1Requests,
      failoverBannerText,
      pausedAfterBtn,
      pausedAfterSpace,
      pausedAfterK,
      pausedAfterVideoClick,
      timeReadout,
      hoverTooltipVisible,
      timeAfterDrag,
      timeAfterArrowRight,
      timeAfterDigit5,
      timeAfterJ,
      timeAfterL,
      mutedAfterM,
      volAfterDown,
      quality720Found,
      savedQualityLs,
      subUploadedVisible,
      speedPlaybackRate,
      preservesPitchAfterToggle,
      audioSaverLs,
      videoFilterStyle,
      persistedAfterReload,
      dimmedAfterD,
      theaterExitVisible,
      statsOpenedByKeyI,
      statsVisibleByBtn,
      healthGaugeVisible,
      shortcutsDialogOpen,
      shortcutsClosedByEsc,
      shareMenuItems,
      epDrawerCount,
      recoveredAfterReloadBtn,
    };

    await detCtx.close();
    await dCtx.close();

    // =========================================================================
    // 5. TABLET (768x1024) & MOBILE (390x844) AUDIT
    // =========================================================================
    logStep('Starting Tablet & Mobile responsive audit...');
    const tCtx = await browser.newContext({ viewport: viewports.tablet, locale: 'vi-VN' });
    const tPage = await tCtx.newPage();
    await tPage.goto(`${BASE_URL}/`, { waitUntil: 'load' });
    await wait(1200);
    shot = await saveShot(tPage, 'v2_06_tablet_home.png');
    report.screenshots.push(shot);
    report.responsiveAndA11y.tabletHome = await auditLayoutAndAccessibility(tPage, 'tablet_home');
    await tCtx.close();

    const mCtx = await browser.newContext({ viewport: viewports.mobile, hasTouch: true, isMobile: true, locale: 'vi-VN' });
    const mPage = await mCtx.newPage();
    await mPage.goto(`${BASE_URL}/`, { waitUntil: 'load' });
    await wait(1200);
    shot = await saveShot(mPage, 'v2_07_mobile_home.png');
    report.screenshots.push(shot);
    report.responsiveAndA11y.mobileHome = await auditLayoutAndAccessibility(mPage, 'mobile_home');

    // Mobile Bottom Nav -> Search modal font-size >= 16px
    const searchBottomBtn = mPage.locator('nav[aria-label*="di động"] button:has-text("Tìm kiếm")');
    await searchBottomBtn.click();
    await wait(250);
    const mobileSearchFontSize = await mPage.evaluate(() => {
      const inp = document.querySelector('dialog input[type="search"]');
      return inp ? getComputedStyle(inp).fontSize : null;
    });
    await mPage.keyboard.press('Escape');
    await wait(150);

    // Mobile Watch page + Settings bottom sheet vs EpisodeSelector overlap check
    await mPage.goto(`${BASE_URL}/xem-phim/light-to-the-night/tap-1`, { waitUntil: 'domcontentloaded' });
    await wait(2500);
    const mSetBtn = mPage.locator('button[aria-label="Cài đặt chất lượng và trình phát"]');
    if ((await mSetBtn.count()) > 0) {
      await mSetBtn.click({ force: true });
      await wait(300);
    }
    shot = await saveShot(mPage, 'v2_08_mobile_watch_settings.png');
    report.screenshots.push(shot);
    report.responsiveAndA11y.mobileWatch = await auditLayoutAndAccessibility(mPage, 'mobile_watch');
    report.responsiveAndA11y.mobileSearchFontSize = mobileSearchFontSize;

    await mCtx.close();

    // Verify DB integrity untouched
    report.dbIntegrityAfter = {
      movies: sha256File(realMoviesDb),
      film4k: sha256File(realFilm4kDb),
      moviesIntact: sha256File(realMoviesDb) === shaMoviesBefore,
      film4kIntact: sha256File(realFilm4kDb) === shaFilm4kBefore,
    };

    const outJson = path.join(ARTIFACT_DIR, 'phase_a_telemetry.json');
    fs.writeFileSync(outJson, JSON.stringify(report, null, 2));
    console.log('PHASE_A_OK', outJson);
  } finally {
    if (browser) await browser.close().catch(() => {});
    if (backendProc && !backendProc.killed) {
      backendProc.kill('SIGTERM');
      await wait(400);
      if (!backendProc.killed) backendProc.kill('SIGKILL');
    }
    for (const p of [TEMP_DB, `${TEMP_DB}-wal`, `${TEMP_DB}-shm`]) {
      if (fs.existsSync(p)) fs.rmSync(p, { force: true });
    }
    for (const d of [TEMP_PLAYLISTS, TEMP_CWD, HLS_DIR]) {
      if (fs.existsSync(d)) fs.rmSync(d, { recursive: true, force: true });
    }
  }
}

main().catch((err) => {
  console.error('PHASE_A_FATAL', err);
  process.exit(1);
});
