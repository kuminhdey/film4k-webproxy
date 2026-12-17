// /Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/run_admin_v2_audit.mjs
// Isolated Live Playwright Real-User Behavior, Performance & Design Audit for Bo Film Admin Panel (/admin)
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { spawn, execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const { chromium } = require('/Users/kuminhdey/MyFPT/rea/node_modules/playwright-core');

const REPO_ROOT = '/Users/kuminhdey/Downloads/webproxy';
const ARTIFACT_DIR = path.join(REPO_ROOT, 'docs', 'audit_artifacts', 'v2_admin');
const BRAIN_DIR = '/Users/kuminhdey/.gemini/antigravity/brain/699b4dd0-deeb-406a-af72-8d2d19ab4cf3';
const REAL_MOVIES_DB = path.join(REPO_ROOT, 'movies.db');
const REAL_FILM4K_DB = path.join(REPO_ROOT, 'film4k.db');
const CHROME_PATH = '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';

const PHASE = process.env.AUDIT_PHASE || 'phase_a_baseline';
const PORT = Number(process.env.AUDIT_PORT || 18102);
const BASE_URL = `http://127.0.0.1:${PORT}`;
const ADMIN_PASSWORD = process.env.ADMIN_PASSWORD || 'AuditAdminPass2026!';
const BACKEND_BIN =
  process.env.BACKEND_BIN || path.join(REPO_ROOT, 'target', 'debug', 'webproxy_backend');
const STATIC_DIR = path.join(REPO_ROOT, 'frontend', 'dist');

const TMP_DB = `/tmp/audit_v2_admin_${PORT}.db`;
const TMP_PLAYLISTS = `/tmp/audit_v2_playlists_${PORT}`;

fs.mkdirSync(ARTIFACT_DIR, { recursive: true });
fs.mkdirSync(BRAIN_DIR, { recursive: true });

function fileDigest(filePath) {
  if (!fs.existsSync(filePath)) return { exists: false };
  const buf = fs.readFileSync(filePath);
  const st = fs.statSync(filePath);
  return {
    exists: true,
    size: st.size,
    mtimeMs: st.mtimeMs,
    sha256: crypto.createHash('sha256').update(buf).digest('hex'),
  };
}

function cleanTmp() {
  for (const suffix of ['', '-wal', '-shm', '-journal']) {
    try {
      fs.rmSync(`${TMP_DB}${suffix}`, { force: true });
    } catch {}
  }
  try {
    fs.rmSync(TMP_PLAYLISTS, { recursive: true, force: true });
  } catch {}
}

function seedIsolatedDatabaseAndPlaylists() {
  cleanTmp();
  // Copy real movies.db read-only to isolated /tmp path so real DB is NEVER touched
  fs.copyFileSync(REAL_MOVIES_DB, TMP_DB);

  // Add 15 extra synthetic movies to isolated /tmp DB so pagination (Page 1 -> Page 2 at limit=25)
  // and sorting/filtering have rich deterministic multi-page data.
  const inserts = [];
  for (let i = 1; i <= 15; i++) {
    const slug = `audit-seed-movie-${String(i).padStart(2, '0')}`;
    const isTv = i % 2 === 0;
    const year = 2010 + i;
    const score = Number((5.5 + (i % 5) * 0.8).toFixed(1));
    const titleVi = isTv ? `Phim Bộ Kiểm Thử ${String(i).padStart(2, '0')}` : `Phim Lẻ Kiểm Thử ${String(i).padStart(2, '0')}`;
    const titleEn = `Audit Seed Title ${String(i).padStart(2, '0')}`;
    const genresJson = JSON.stringify(isTv ? ['Chính Kịch', 'Tâm Lý'] : ['Hành Động', 'Khoa Học Viễn Tưởng']);
    inserts.push(
      `INSERT OR IGNORE INTO movies (slug, movie_type, title_vi, title_en, year, quality, score, genres, country, poster, backdrop, overview, total_episodes, stream_url) VALUES ('${slug}', '${isTv ? 'tv' : 'movie'}', '${titleVi}', '${titleEn}', ${year}, 'FHD', ${score}, '${genresJson}', 'Âu Mỹ', '/logo-64.png', '/logo-64.png', 'Mô tả phim kiểm thử ${i}', ${isTv ? 12 : 1}, 'https://example.com/${slug}/master.m3u8');`
    );
  }
  execFileSync('sqlite3', [TMP_DB, inserts.join('\n')], { stdio: 'pipe' });

  // Pre-seed two cached M3U8 playlist directories in /tmp/audit_v2_playlists_18102
  fs.mkdirSync(path.join(TMP_PLAYLISTS, 'arsenal-military-academy'), { recursive: true });
  fs.writeFileSync(
    path.join(TMP_PLAYLISTS, 'arsenal-military-academy', 'master.m3u8'),
    '#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1920x1080\nv0.m3u8\n',
    'utf8'
  );
  fs.writeFileSync(
    path.join(TMP_PLAYLISTS, 'arsenal-military-academy', 'v0.m3u8'),
    '#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\nhttps://cdn.example/seg0.ts\n#EXT-X-ENDLIST\n',
    'utf8'
  );

  fs.mkdirSync(path.join(TMP_PLAYLISTS, 'desire'), { recursive: true });
  fs.writeFileSync(
    path.join(TMP_PLAYLISTS, 'desire', 'master.m3u8'),
    '#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=1500000,RESOLUTION=1280x720\nv0.m3u8\n',
    'utf8'
  );
}

async function waitForHealth(url, timeoutMs = 20000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(url);
      if (res.ok) return true;
    } catch {}
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`Backend did not become healthy at ${url} within ${timeoutMs}ms`);
}

async function saveScreenshot(page, filename, fullPage = false) {
  const brainPath = path.join(BRAIN_DIR, filename);
  const repoPath = path.join(ARTIFACT_DIR, filename);
  await page.screenshot({ path: brainPath, fullPage });
  fs.copyFileSync(brainPath, repoPath);
  return { brainPath, repoPath };
}

// Comprehensive DOM audit: WCAG 2.1/2.2 contrast, touch targets, palette purple/violet check,
// emoji check, macOS dots check, horizontal overflow, mobile input font-size, heading order, focus ring
async function runVisualAndA11yAudit(page, label) {
  return await page.evaluate((viewLabel) => {
    function parseRgb(str) {
      if (!str) return null;
      const m = str.match(/rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)(?:\s*,\s*([\d.]+))?\s*\)/i);
      if (!m) return null;
      return { r: +m[1], g: +m[2], b: +m[3], a: m[4] !== undefined ? +m[4] : 1 };
    }
    function blend(fg, bg) {
      const a = fg.a + bg.a * (1 - fg.a);
      if (a === 0) return { r: 6, g: 11, b: 5, a: 1 };
      return {
        r: (fg.r * fg.a + bg.r * bg.a * (1 - fg.a)) / a,
        g: (fg.g * fg.a + bg.g * bg.a * (1 - fg.a)) / a,
        b: (fg.b * fg.a + bg.b * bg.a * (1 - fg.a)) / a,
        a,
      };
    }
    function relLum({ r, g, b }) {
      const conv = (c) => {
        const s = c / 255;
        return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
      };
      return 0.2126 * conv(r) + 0.7152 * conv(g) + 0.0722 * conv(b);
    }
    function contrast(c1, c2) {
      const l1 = relLum(c1);
      const l2 = relLum(c2);
      return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
    }
    function rgbToHsl(r, g, b) {
      r /= 255;
      g /= 255;
      b /= 255;
      const max = Math.max(r, g, b);
      const min = Math.min(r, g, b);
      const l = (max + min) / 2;
      let h = 0;
      let s = 0;
      if (max !== min) {
        const d = max - min;
        s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
        switch (max) {
          case r:
            h = ((g - b) / d + (g < b ? 6 : 0)) * 60;
            break;
          case g:
            h = ((b - r) / d + 2) * 60;
            break;
          case b:
            h = ((r - g) / d + 4) * 60;
            break;
        }
      }
      return { h, s, l };
    }
    function isPurpleOrViolet(rgb) {
      if (!rgb || rgb.a < 0.08) return false;
      const { h, s, l } = rgbToHsl(rgb.r, rgb.g, rgb.b);
      return s >= 0.2 && l >= 0.08 && l <= 0.92 && h >= 255 && h <= 315;
    }
    function isVisible(el) {
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) return false;
      const rect = el.getBoundingClientRect();
      return rect.width > 0 && rect.height > 0;
    }
    function effectiveBg(el) {
      const chain = [];
      let cur = el;
      while (cur && cur.nodeType === 1) {
        const cs = getComputedStyle(cur);
        const bg = parseRgb(cs.backgroundColor);
        if (bg && bg.a > 0) chain.unshift(bg);
        cur = cur.parentElement;
      }
      let acc = { r: 6, g: 11, b: 5, a: 1 }; // #060b05 Avocado Cinema base
      for (const layer of chain) acc = blend(layer, acc);
      return acc;
    }
    function describeEl(el) {
      const tag = el.tagName.toLowerCase();
      const id = el.id ? `#${el.id}` : '';
      const txt = (el.innerText || el.getAttribute('aria-label') || '').trim().slice(0, 40);
      return `${tag}${id}${txt ? `("${txt}")` : ''}`;
    }

    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const scrollW = document.documentElement.scrollWidth;
    const horizontalOverflowPx = Math.max(0, scrollW - vw);

    // 1. Purple/Violet check across all visible elements
    const purpleElements = [];
    const emojiHits = [];
    const emojiRegex = /\p{Extended_Pictographic}/u;
    const macosDotCandidates = [];

    const allEls = Array.from(document.querySelectorAll('*'));
    for (const el of allEls) {
      if (!isVisible(el)) continue;
      const cs = getComputedStyle(el);
      const fg = parseRgb(cs.color);
      const bg = parseRgb(cs.backgroundColor);
      const bc = parseRgb(cs.borderTopColor);
      if (isPurpleOrViolet(fg) || isPurpleOrViolet(bg) || isPurpleOrViolet(bc)) {
        purpleElements.push({
          el: describeEl(el),
          color: cs.color,
          bg: cs.backgroundColor,
          border: cs.borderTopColor,
        });
      }
      // Direct text nodes for emoji scan
      for (const node of el.childNodes) {
        if (node.nodeType === Node.TEXT_NODE && node.nodeValue && emojiRegex.test(node.nodeValue)) {
          emojiHits.push({ el: describeEl(el), text: node.nodeValue.trim().slice(0, 60) });
        }
      }
      // Detect macOS window dots (3 small circular colored spans inside same parent)
      const rect = el.getBoundingClientRect();
      if (
        rect.width >= 8 &&
        rect.width <= 16 &&
        rect.height >= 8 &&
        rect.height <= 16 &&
        cs.borderRadius &&
        (cs.borderRadius.includes('9999') || cs.borderRadius.includes('50%'))
      ) {
        const siblings = el.parentElement ? Array.from(el.parentElement.children) : [];
        const roundSiblings = siblings.filter((s) => {
          const r = s.getBoundingClientRect();
          const sc = getComputedStyle(s);
          return (
            r.width >= 8 &&
            r.width <= 16 &&
            r.height >= 8 &&
            r.height <= 16 &&
            (sc.borderRadius.includes('9999') || sc.borderRadius.includes('50%'))
          );
        });
        if (roundSiblings.length === 3) {
          macosDotCandidates.push(describeEl(el.parentElement));
        }
      }
    }

    // 2. Contrast check on visible text-bearing elements
    const contrastFailures = [];
    let contrastChecked = 0;
    for (const el of allEls) {
      if (!isVisible(el)) continue;
      // Only check leaf text elements
      const hasDirectText = Array.from(el.childNodes).some(
        (n) => n.nodeType === Node.TEXT_NODE && n.nodeValue && n.nodeValue.trim().length > 0
      );
      if (!hasDirectText) continue;
      const cs = getComputedStyle(el);
      const rawFg = parseRgb(cs.color);
      if (!rawFg) continue;
      const bg = effectiveBg(el);
      const fg = rawFg.a < 1 ? blend(rawFg, bg) : rawFg;
      const ratio = contrast(fg, bg);
      const fontSize = parseFloat(cs.fontSize);
      const fontWeight = parseInt(cs.fontWeight, 10) || 400;
      const isLarge = fontSize >= 24 || (fontSize >= 18.66 && fontWeight >= 700);
      const isDisabled = el.hasAttribute('disabled') || el.closest('[disabled]') !== null;
      const threshold = isLarge ? 3.0 : 4.5;
      contrastChecked++;
      if (!isDisabled && ratio < threshold) {
        contrastFailures.push({
          el: describeEl(el),
          ratio: Number(ratio.toFixed(2)),
          threshold,
          fontSize,
          fg: cs.color,
          bg: `rgb(${Math.round(bg.r)}, ${Math.round(bg.g)}, ${Math.round(bg.b)})`,
        });
      }
    }

    // 3. Touch targets (>= 44x44px and WCAG 2.2 >= 24x24px) & input font-size on mobile
    const interactive = Array.from(
      document.querySelectorAll('button, a, input:not([type="hidden"]), select, textarea')
    ).filter(isVisible);
    const touchFailures44 = [];
    const touchFailures24 = [];
    const mobileSmallInputs = [];
    const unnamedControls = [];
    for (const el of interactive) {
      const rect = el.getBoundingClientRect();
      const w = Math.round(rect.width * 10) / 10;
      const h = Math.round(rect.height * 10) / 10;
      if (w < 44 || h < 44) {
        touchFailures44.push({ el: describeEl(el), w, h });
      }
      if (w < 24 || h < 24) {
        touchFailures24.push({ el: describeEl(el), w, h });
      }
      if (['INPUT', 'SELECT', 'TEXTAREA'].includes(el.tagName)) {
        const fsPx = parseFloat(getComputedStyle(el).fontSize);
        if (vw <= 480 && fsPx < 16) {
          mobileSmallInputs.push({ el: describeEl(el), fontSize: fsPx });
        }
      }
      const accessibleName =
        (el.getAttribute('aria-label') ||
          el.getAttribute('title') ||
          el.innerText ||
          (el.id && document.querySelector(`label[for="${el.id}"]`)?.textContent) ||
          '').trim();
      if (!accessibleName) {
        unnamedControls.push(describeEl(el));
      }
    }

    // 4. Headings & Landmarks
    const headings = Array.from(document.querySelectorAll('h1, h2, h3, h4, h5, h6'))
      .filter(isVisible)
      .map((h) => ({ level: Number(h.tagName[1]), text: h.innerText.trim().slice(0, 60) }));
    const headingSkips = [];
    for (let i = 1; i < headings.length; i++) {
      if (headings[i].level - headings[i - 1].level > 1) {
        headingSkips.push({ prev: headings[i - 1], cur: headings[i] });
      }
    }
    const h1Count = headings.filter((h) => h.level === 1).length;
    const hasMain = Boolean(document.querySelector('main'));
    const hasSkipLink = Boolean(document.querySelector('a.skip-link, a[href="#main"], a[href="#top"]'));
    const htmlLang = document.documentElement.getAttribute('lang');

    // 5. Header + Card 1 + Table/Mobile-list specific checks
    const headerEl = document.querySelector('header');
    const headerRect = headerEl ? headerEl.getBoundingClientRect() : null;
    const statCards = Array.from(
      document.querySelectorAll('section[aria-label="Chỉ số vận hành thời gian thực"] > div')
    ).map((card, idx) => {
      const r = card.getBoundingClientRect();
      return {
        index: idx + 1,
        x: Math.round(r.x),
        y: Math.round(r.y),
        width: Math.round(r.width),
        height: Math.round(r.height),
        overflowsViewport: r.right > vw + 1,
        textPreview: card.innerText.replace(/\s+/g, ' ').trim().slice(0, 80),
      };
    });

    const desktopTableVisible = Boolean(
      document.querySelector('table') && isVisible(document.querySelector('table'))
    );
    const mobileListEl = document.querySelector('[role="list"][aria-label*="di động"]');
    const mobileCardsVisible = Boolean(mobileListEl && isVisible(mobileListEl));

    // Check any broken images
    const brokenImages = Array.from(document.querySelectorAll('img'))
      .filter(isVisible)
      .filter((img) => !img.complete || img.naturalWidth === 0)
      .map((img) => img.getAttribute('src'));

    return {
      label: viewLabel,
      viewport: { vw, vh },
      horizontalOverflowPx,
      purpleCount: purpleElements.length,
      purpleElements: purpleElements.slice(0, 10),
      emojiCount: emojiHits.length,
      emojiHits: emojiHits.slice(0, 10),
      macosDotCount: macosDotCandidates.length,
      contrastChecked,
      contrastFailureCount: contrastFailures.length,
      contrastFailures: contrastFailures.slice(0, 15),
      interactiveCount: interactive.length,
      touchFailures44Count: touchFailures44.length,
      touchFailures44: touchFailures44.slice(0, 15),
      touchFailures24Count: touchFailures24.length,
      mobileSmallInputs,
      unnamedControls,
      h1Count,
      headings,
      headingSkips,
      hasMain,
      hasSkipLink,
      htmlLang,
      headerRect: headerRect
        ? {
            width: Math.round(headerRect.width),
            height: Math.round(headerRect.height),
            bottom: Math.round(headerRect.bottom),
          }
        : null,
      statCards,
      desktopTableVisible,
      mobileCardsVisible,
      brokenImages,
    };
  }, label);
}

async function collectPerfMetrics(page) {
  return await page.evaluate(() => {
    const nav = performance.getEntriesByType('navigation')[0];
    const paints = performance.getEntriesByType('paint');
    const fcpEntry = paints.find((p) => p.name === 'first-contentful-paint');
    const resources = performance.getEntriesByType('resource');

    let totalTransfer = nav ? nav.transferSize || 0 : 0;
    let jsTransfer = 0;
    let cssTransfer = 0;
    const jsBundles = [];
    for (const r of resources) {
      totalTransfer += r.transferSize || 0;
      if (r.name.includes('.js')) {
        jsTransfer += r.transferSize || 0;
        jsBundles.push({
          name: r.name.split('/').pop(),
          transferSize: r.transferSize,
          encodedBodySize: r.encodedBodySize,
          decodedBodySize: r.decodedBodySize,
          durationMs: Number(r.duration.toFixed(1)),
        });
      } else if (r.name.includes('.css')) {
        cssTransfer += r.transferSize || 0;
      }
    }

    return {
      ttfbMs: nav ? Number((nav.responseStart - nav.requestStart).toFixed(2)) : null,
      domContentLoadedMs: nav ? Number(nav.domContentLoadedEventEnd.toFixed(2)) : null,
      loadEventMs: nav ? Number(nav.loadEventEnd.toFixed(2)) : null,
      fcpMs: fcpEntry ? Number(fcpEntry.startTime.toFixed(2)) : null,
      lcpMs: window.__AUDIT_LCP__ != null ? Number(window.__AUDIT_LCP__.toFixed(2)) : null,
      cls: window.__AUDIT_CLS__ != null ? Number(window.__AUDIT_CLS__.toFixed(4)) : 0,
      docTransferBytes: nav ? nav.transferSize : null,
      docEncodedBytes: nav ? nav.encodedBodySize : null,
      docDecodedBytes: nav ? nav.decodedBodySize : null,
      totalTransferBytes: totalTransfer,
      jsTransferBytes: jsTransfer,
      cssTransferBytes: cssTransfer,
      resourceCount: resources.length + 1,
      jsBundles,
    };
  });
}

async function injectWebVitalsObservers(page) {
  await page.addInitScript(() => {
    window.__AUDIT_LCP__ = null;
    window.__AUDIT_CLS__ = 0;
    try {
      new PerformanceObserver((list) => {
        const entries = list.getEntries();
        if (entries.length) {
          window.__AUDIT_LCP__ = entries[entries.length - 1].startTime;
        }
      }).observe({ type: 'largest-contentful-paint', buffered: true });
    } catch {}
    try {
      new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          if (!entry.hadRecentInput) {
            window.__AUDIT_CLS__ += entry.value;
          }
        }
      }).observe({ type: 'layout-shift', buffered: true });
    } catch {}
  });
}

async function main() {
  const results = {
    phase: PHASE,
    timestamp: new Date().toISOString(),
    gitHead: execFileSync('git', ['rev-parse', '--short', 'HEAD'], { cwd: REPO_ROOT })
      .toString()
      .trim(),
    backendBin: BACKEND_BIN,
    port: PORT,
    dbIntegrity: {
      before: {
        moviesDb: fileDigest(REAL_MOVIES_DB),
        film4kDb: fileDigest(REAL_FILM4K_DB),
      },
      after: null,
    },
    consoleErrors: [],
    pageErrors: [],
    failedResponses: [],
    responseHeadersSample: {},
    screenshots: [],
    checks: {},
    performance: {},
    responsiveAudits: {},
  };

  let backendProc = null;
  let browser = null;

  try {
    seedIsolatedDatabaseAndPlaylists();

    backendProc = spawn(BACKEND_BIN, [], {
      cwd: REPO_ROOT,
      env: {
        ...process.env,
        HOST: '127.0.0.1',
        PORT: String(PORT),
        DATABASE_PATH: TMP_DB,
        PLAYLISTS_DIR: TMP_PLAYLISTS,
        STATIC_DIR,
        ADMIN_PASSWORD,
        SEED_JSON_PATH: path.join(REPO_ROOT, 'film4k_master_database.json'),
        RUST_LOG: 'webproxy_backend=info',
      },
      stdio: ['ignore', 'pipe', 'pipe'],
    });

    const backendStderr = [];
    backendProc.stderr.on('data', (d) => backendStderr.push(d.toString().slice(0, 300)));
    backendProc.stdout.on('data', (d) => backendStderr.push(d.toString().slice(0, 300)));

    await waitForHealth(`${BASE_URL}/api/health/live`, 20000);

    // Sample response headers on /admin and JS bundle for compression & Cache-Control baseline
    const htmlRes = await fetch(`${BASE_URL}/admin`, {
      headers: { 'Accept-Encoding': 'gzip, deflate, br' },
    });
    results.responseHeadersSample.adminHtml = {
      status: htmlRes.status,
      contentEncoding: htmlRes.headers.get('content-encoding'),
      cacheControl: htmlRes.headers.get('cache-control'),
      contentType: htmlRes.headers.get('content-type'),
      serverTiming: htmlRes.headers.get('server-timing'),
    };
    const assetsDir = path.join(STATIC_DIR, 'assets');
    const adminJsFile = fs.readdirSync(assetsDir).find((f) => f.startsWith('AdminDashboard-') && f.endsWith('.js'));
    if (adminJsFile) {
      const jsRes = await fetch(`${BASE_URL}/assets/${adminJsFile}`, {
        headers: { 'Accept-Encoding': 'gzip, deflate, br' },
      });
      results.responseHeadersSample.adminJsChunk = {
        file: adminJsFile,
        status: jsRes.status,
        contentEncoding: jsRes.headers.get('content-encoding'),
        cacheControl: jsRes.headers.get('cache-control'),
        contentLength: jsRes.headers.get('content-length'),
      };
    }

    browser = await chromium.launch({
      executablePath: CHROME_PATH,
      headless: true,
      args: ['--no-sandbox', '--disable-dev-shm-usage'],
    });

    const context = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      acceptDownloads: true,
    });
    const page = await context.newPage();
    await injectWebVitalsObservers(page);

    let tracking401AfterLogout = false;
    const postLogout401s = [];
    let lastLoginSetCookie = null;

    page.on('console', (msg) => {
      if (msg.type() === 'error') {
        results.consoleErrors.push(msg.text());
      }
    });
    page.on('pageerror', (err) => {
      results.pageErrors.push(err.message);
    });
    page.on('response', async (res) => {
      const url = res.url();
      const status = res.status();
      if (url.includes('/api/admin/login') && status === 200) {
        const hdrs = await res.allHeaders().catch(() => ({}));
        lastLoginSetCookie = hdrs['set-cookie'] || null;
      }
      if (tracking401AfterLogout && url.includes('/api/admin/') && status === 401) {
        postLogout401s.push({ url, status });
      }
      if (status >= 400 && !url.includes('/api/admin/login') && !url.includes('/api/admin/crawler/trigger')) {
        results.failedResponses.push({ url, status });
      }
    });

    // =========================================================================
    // 1. ADMIN AUTH & SECURITY UX (Desktop 1440x900)
    // =========================================================================
    await page.goto(`${BASE_URL}/admin`, { waitUntil: 'networkidle' });
    await page.waitForSelector('#admin-password', { timeout: 10000 });
    await page.waitForTimeout(400);

    results.performance.loginColdLoad = await collectPerfMetrics(page);
    results.responsiveAudits.loginDesktop = await runVisualAndA11yAudit(page, 'login_desktop_1440x900');

    const s1 = await saveScreenshot(page, `v2_admin_${PHASE}_01_login_desktop.png`, false);
    results.screenshots.push({ name: 'login_desktop', ...s1, caption: 'Admin login gate unauthenticated desktop 1440x900' });

    // 1a. Unauthenticated /api/admin/stats must return 401
    const unauthStatsStatus = await page.evaluate(async () => {
      const r = await fetch('/api/admin/stats', { credentials: 'include' });
      return r.status;
    });

    // 1b. Empty submit -> role="alert"
    await page.click('button[type="submit"]');
    await page.waitForSelector('#admin-auth-error[role="alert"]', { timeout: 5000 });
    const emptySubmitError = await page.textContent('#admin-auth-error');
    const emptyAriaInvalid = await page.getAttribute('#admin-password', 'aria-invalid');

    // 1c. Password eye toggle (>= 44x44px, toggles password <-> text, aria-pressed)
    const eyeBtn = page.locator('button[aria-controls="admin-password"]');
    const eyeBox = await eyeBtn.boundingBox();
    const typeBefore = await page.getAttribute('#admin-password', 'type');
    await eyeBtn.click();
    const typeAfterShow = await page.getAttribute('#admin-password', 'type');
    const pressedAfterShow = await eyeBtn.getAttribute('aria-pressed');
    await eyeBtn.click();
    const typeAfterHide = await page.getAttribute('#admin-password', 'type');

    // 1d. Wrong password error (1 attempt only here; 5x brute-force tested after logout!)
    await page.fill('#admin-password', 'WrongPassword999!');
    await page.click('button[type="submit"]');
    await page.waitForFunction(
      () => {
        const el = document.querySelector('#admin-auth-error');
        return el && el.textContent && !el.textContent.includes('Vui lòng nhập');
      },
      { timeout: 5000 }
    );
    const wrongPassError = await page.textContent('#admin-auth-error');

    // 1e. Login with Enter key -> HttpOnly; SameSite=Strict cookie & 0 raw tokens in sessionStorage
    await page.fill('#admin-password', ADMIN_PASSWORD);
    await page.locator('#admin-password').press('Enter');
    await page.waitForSelector('h1:has-text("Bảng Điều Khiển Quản Trị")', { timeout: 10000 });
    await page.waitForSelector('table tbody tr', { timeout: 10000 });
    await page.waitForTimeout(500);

    const storageAfterLogin = await page.evaluate(() => {
      const entries = {};
      for (let i = 0; i < sessionStorage.length; i++) {
        const k = sessionStorage.key(i);
        entries[k] = sessionStorage.getItem(k);
      }
      return {
        sessionStorage: entries,
        documentCookie: document.cookie,
      };
    });
    const hasRawTokenInStorage =
      Boolean(storageAfterLogin.sessionStorage.bofilm_admin_token) ||
      Object.values(storageAfterLogin.sessionStorage).some((v) => String(v).includes('adm_'));
    const cookieVisibleToJs = storageAfterLogin.documentCookie.includes('bofilm_admin_session');

    // Check cookie via Playwright context cookies (can inspect HttpOnly & sameSite)
    const contextCookies = await context.cookies(BASE_URL);
    const sessionCookie = contextCookies.find((c) => c.name === 'bofilm_admin_session') || null;

    // 1f. Reload session persistence + authenticated dashboard performance benchmark
    await page.reload({ waitUntil: 'networkidle' });
    await page.waitForSelector('h1:has-text("Bảng Điều Khiển Quản Trị")', { timeout: 10000 });
    await page.waitForSelector('table tbody tr', { timeout: 10000 });
    await page.waitForTimeout(600);
    results.performance.dashboardAuthenticatedReload = await collectPerfMetrics(page);

    const statsHeadersResp = await page.evaluate(async () => {
      const t0 = performance.now();
      const res = await fetch('/api/admin/stats', { credentials: 'include', cache: 'no-store' });
      const data = await res.json();
      return {
        status: res.status,
        durationMs: Number((performance.now() - t0).toFixed(2)),
        cacheControl: res.headers.get('cache-control'),
        contentEncoding: res.headers.get('content-encoding'),
        serverTiming: res.headers.get('server-timing'),
        data,
      };
    });
    results.performance.adminStatsApi = {
      status: statsHeadersResp.status,
      durationMs: statsHeadersResp.durationMs,
      cacheControl: statsHeadersResp.cacheControl,
      contentEncoding: statsHeadersResp.contentEncoding,
      serverTiming: statsHeadersResp.serverTiming,
    };

    const s2 = await saveScreenshot(page, `v2_admin_${PHASE}_02_dashboard_desktop.png`, false);
    results.screenshots.push({ name: 'dashboard_desktop', ...s2, caption: 'Admin dashboard desktop 1440x900 overview' });

    const s2Full = await saveScreenshot(page, `v2_admin_${PHASE}_02b_dashboard_desktop_full.png`, true);
    results.screenshots.push({ name: 'dashboard_desktop_full', ...s2Full, caption: 'Admin dashboard full page desktop 1440x900' });

    results.checks.authAndSecurity = {
      unauthStatsStatus,
      emptySubmitAlert: emptySubmitError?.trim(),
      emptyAriaInvalid,
      eyeToggleSize: eyeBox ? { w: Math.round(eyeBox.width), h: Math.round(eyeBox.height) } : null,
      eyeTogglePass44: Boolean(eyeBox && eyeBox.width >= 44 && eyeBox.height >= 44),
      eyeToggleTransitions: { typeBefore, typeAfterShow, pressedAfterShow, typeAfterHide },
      wrongPassAlert: wrongPassError?.trim(),
      enterLoginSucceeded: true,
      setCookieHeader: lastLoginSetCookie,
      cookieMeta: sessionCookie
        ? {
            httpOnly: sessionCookie.httpOnly,
            sameSite: sessionCookie.sameSite,
            path: sessionCookie.path,
          }
        : null,
      hasRawTokenInStorage,
      cookieVisibleToJs,
      sessionStorageKeys: Object.keys(storageAfterLogin.sessionStorage),
      reloadSessionPersisted: await page.isVisible('h1:has-text("Bảng Điều Khiển Quản Trị")'),
    };

    // =========================================================================
    // 2. DASHBOARD PERFORMANCE, ADMIN CLOCK ISOLATION & STATS VERIFICATION
    // =========================================================================
    // Check AdminClock updates without mutating table rows
    const clockIsolation = await page.evaluate(async () => {
      const clockEl = document.querySelector('[aria-label^="Đồng hồ hệ thống:"]');
      const tbody = document.querySelector('table tbody');
      if (!clockEl || !tbody) return { ok: false, reason: 'missing clock or tbody' };
      const t0 = clockEl.textContent?.trim();
      let tbodyMutations = 0;
      const obs = new MutationObserver((muts) => {
        tbodyMutations += muts.length;
      });
      obs.observe(tbody, { childList: true, subtree: true, attributes: true, characterData: true });
      await new Promise((r) => setTimeout(r, 2300));
      obs.disconnect();
      const t1 = clockEl.textContent?.trim();
      return {
        ok: t0 !== t1 && tbodyMutations === 0,
        t0,
        t1,
        clockChanged: t0 !== t1,
        tbodyMutations,
      };
    });

    // Check Stats Cards (DB size > 0 B, cached count >= 2, copy "mỗi 1 giờ")
    const statsCardsText = await page.evaluate(() => {
      const cards = Array.from(
        document.querySelectorAll('section[aria-label="Chỉ số vận hành thời gian thực"] > div')
      );
      return cards.map((c) => c.innerText.replace(/\s+/g, ' ').trim());
    });

    // Check pre-seeded cached slug badge in table (search for arsenal-military-academy)
    await page.fill('#admin-movie-search', 'arsenal-military-academy');
    await page.waitForTimeout(550);
    const seededCachedRowBadge = await page.evaluate(() => {
      const row = document.querySelector('table tbody tr');
      return row ? row.innerText.replace(/\s+/g, ' ').trim() : null;
    });

    results.checks.dashboardTelemetryAndStats = {
      clockIsolation,
      apiStats: {
        total_movies: statsHeadersResp.data?.total_movies,
        cached_m3u8_count: statsHeadersResp.data?.cached_m3u8_count,
        database_bytes: statsHeadersResp.data?.disk_usage?.database_bytes,
        playlists_bytes: statsHeadersResp.data?.disk_usage?.playlists_bytes,
        human_readable: statsHeadersResp.data?.disk_usage?.human_readable,
      },
      dbSizePositive: (statsHeadersResp.data?.disk_usage?.database_bytes || 0) > 0,
      hasHourlyCopy: statsCardsText.some((t) => t.includes('mỗi 1 giờ')),
      seededCachedBadgeDetected: Boolean(
        seededCachedRowBadge && seededCachedRowBadge.includes('Có mục playlist cache')
      ),
      seededCachedRowPreview: seededCachedRowBadge?.slice(0, 140),
      statsCardsText,
    };

    // =========================================================================
    // 3. REAL-USER ADMIN OPERATIONS
    // =========================================================================
    // 3a. Per-movie Cache Clear (Cancel -> Confirm) + HTTP 500 error Toast check
    const clearCacheBtn = page.locator('table tbody tr').first().locator('button:has-text("Xóa Cache")');
    await clearCacheBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    const confirmModalTitle = await page.textContent('#admin-confirm-title');

    // Keyboard focus trap test inside AdminConfirmDialog!
    const confirmFocusTrap = await page.evaluate(() => {
      const dialog = document.querySelector('dialog[open]');
      if (!dialog) return { open: false };
      const focusables = Array.from(
        dialog.querySelectorAll('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])')
      );
      return {
        open: true,
        focusableCount: focusables.length,
        activeInsideOnOpen: dialog.contains(document.activeElement),
        activeTag: document.activeElement?.tagName,
      };
    });
    // Tab 6 times and check if focus ever escapes dialog
    let confirmEscapedTab = false;
    for (let i = 0; i < 6; i++) {
      await page.keyboard.press('Tab');
      const inside = await page.evaluate(() => {
        const d = document.querySelector('dialog[open]');
        return Boolean(d && d.contains(document.activeElement));
      });
      if (!inside) confirmEscapedTab = true;
    }

    // Cancel via button
    await page.click('dialog[open] button:has-text("Hủy bỏ")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    const stillCachedAfterCancel = (await page.textContent('table tbody tr'))?.includes('Có mục playlist cache');

    // Now test simulated HTTP 500 error on per-movie cache clear!
    await page.route('**/api/admin/cache/clear/arsenal-military-academy', async (route) => {
      await route.fulfill({
        status: 500,
        contentType: 'application/json',
        body: JSON.stringify({ success: false, error: 'Simulated disk I/O error (500)' }),
      });
    });
    await clearCacheBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa cache phim này")');
    await page.waitForSelector('[role="alert"]', { timeout: 5000 });
    await page.waitForTimeout(200);

    const errorToastInfo = await page.evaluate(() => {
      const toast = document.querySelector('div[role="alert"].fixed');
      const header = document.querySelector('header');
      if (!toast) return { found: false };
      const tRect = toast.getBoundingClientRect();
      const hRect = header ? header.getBoundingClientRect() : { bottom: 0 };
      const cs = getComputedStyle(toast);
      return {
        found: true,
        role: toast.getAttribute('role'),
        ariaLive: toast.getAttribute('aria-live'),
        text: toast.innerText.trim(),
        bgColor: cs.backgroundColor,
        borderColor: cs.borderColor,
        isRedVariant: toast.className.includes('border-red') || toast.className.includes('bg-[#170a0a]'),
        isGreenFalsePositive: toast.className.includes('border-lime'),
        toastTop: Math.round(tRect.top),
        headerBottom: Math.round(hRect.bottom),
        belowHeader: tRect.top >= hRect.bottom,
      };
    });
    const s500 = await saveScreenshot(page, `v2_admin_${PHASE}_03_error_toast_500.png`, false);
    results.screenshots.push({ name: 'error_toast_500', ...s500, caption: 'Red error alert toast on simulated HTTP 500' });

    // Close dialog (note: on 500 error, confirmDialog stays open so user can retry or cancel)
    if (await page.isVisible('dialog[open]')) {
      await page.click('dialog[open] button:has-text("Hủy bỏ")');
      await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    }
    await page.unroute('**/api/admin/cache/clear/arsenal-military-academy');

    // Now perform REAL per-movie cache clear!
    await clearCacheBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa cache phim này")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    await page.waitForTimeout(400);
    const badgeAfterPerMovieClear = await page.textContent('table tbody tr');
    const arsenalDirExistsAfterClear = fs.existsSync(path.join(TMP_PLAYLISTS, 'arsenal-military-academy'));

    // Clear search
    const clearSearchBtn = page.locator('button[aria-label="Xóa từ khóa tìm kiếm"]');
    if (await clearSearchBtn.isVisible()) {
      await clearSearchBtn.click();
      await page.waitForTimeout(450);
    }

    // 3b. Global "Xóa Toàn Bộ Cache M3U8" (Cancel -> Confirm)
    const globalClearBtn = page.locator('button:has-text("Xóa Toàn Bộ Cache M3U8")');
    await globalClearBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Hủy bỏ")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    const desireExistsAfterCancel = fs.existsSync(path.join(TMP_PLAYLISTS, 'desire'));

    await globalClearBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa toàn bộ cache")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    await page.waitForTimeout(400);
    const remainingPlaylistDirs = fs.existsSync(TMP_PLAYLISTS)
      ? fs.readdirSync(TMP_PLAYLISTS).filter((f) => fs.statSync(path.join(TMP_PLAYLISTS, f)).isDirectory())
      : [];

    results.checks.cacheManagement = {
      confirmModalTitle,
      confirmFocusTrap: { ...confirmFocusTrap, escapedViaTab: confirmEscapedTab },
      stillCachedAfterCancel,
      errorToast500: errorToastInfo,
      perMovieClearFlippedToUncached: Boolean(badgeAfterPerMovieClear?.includes('Chưa có cache')),
      arsenalDirDeletedOnDisk: !arsenalDirExistsAfterClear,
      globalClearCancelPreservedDir: desireExistsAfterCancel,
      globalClearRemainingDirs: remainingPlaylistDirs.length,
    };

    // 3c. Crawler Controls: invalid mode (400), Full modal Cancel vs Confirm, valid modes (latest/prewarm), disabled states, Stop
    const invalidModeResp = await page.evaluate(async () => {
      const r = await fetch('/api/admin/crawler/trigger', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ mode: 'invalid_mode_xyz' }),
      });
      return { status: r.status, body: await r.json().catch(() => null) };
    });

    // Full crawl modal cancel
    const fullCrawlBtn = page.locator('section[aria-labelledby="crawler-controls-heading"] button').first();
    await fullCrawlBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    const fullModalTitle = await page.textContent('#admin-confirm-title');
    await page.click('dialog[open] button:has-text("Hủy bỏ")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });

    // Trigger `latest` via UI button
    const latestBtn = page.locator('button:has-text("Cập nhật phim mới"), button:has-text("Cập Nhật Phim Mới"), button:has-text("Đồng Bộ Phim Mới")').first();
    const crawlerButtonsText = await page.evaluate(() =>
      Array.from(document.querySelectorAll('section[aria-labelledby="crawler-controls-heading"] button')).map((b) => b.innerText.trim())
    );
    const latestBtnClick = page.locator('section[aria-labelledby="crawler-controls-heading"] button').nth(1);
    await latestBtnClick.click();
    await page.waitForTimeout(450);
    const runningVisualStateLive = await page.evaluate(() => {
      const btns = Array.from(document.querySelectorAll('section[aria-labelledby="crawler-controls-heading"] button'));
      return btns.map((b) => ({
        text: b.innerText.trim(),
        disabled: b.disabled,
        opacity: getComputedStyle(b).opacity,
        cursor: getComputedStyle(b).cursor,
      }));
    });

    // Stop crawler
    const stopBtn = page.locator('button:has-text("Dừng Crawler"), button:has-text("Tắt Tự Động")').first();
    if (await stopBtn.isEnabled()) {
      await stopBtn.click();
      await page.waitForTimeout(600);
    }
    // Wait briefly until crawler finishes halting if running
    await page.waitForTimeout(700);

    // Also test warmup/prewarm API directly or via UI button
    const prewarmApiResp = await page.evaluate(async () => {
      const r = await fetch('/api/admin/crawler/warmup', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
      });
      return { status: r.status, body: await r.json().catch(() => null) };
    });
    await page.evaluate(async () => {
      await fetch('/api/admin/crawler/stop', { method: 'POST', credentials: 'include' });
    });

    // Deterministically verify disabled visual states when stats report crawler_is_running: true
    await page.route('**/api/admin/stats', async (route) => {
      const resp = await route.fetch();
      const json = await resp.json();
      json.crawler_is_running = true;
      json.crawler_progress_percent = 42;
      json.crawler_processed = 12;
      json.crawler_total = 29;
      json.crawler_current_movie = 'arsenal-military-academy';
      await route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(json) });
    });
    await page.click('button:has-text("Làm Mới Số Liệu")');
    await page.waitForTimeout(500);
    const runningVisualStateDeterministic = await page.evaluate(() => {
      const btns = Array.from(document.querySelectorAll('section[aria-labelledby="crawler-controls-heading"] button'));
      return btns.map((b) => ({
        text: b.innerText.trim(),
        disabled: b.disabled,
        opacity: getComputedStyle(b).opacity,
        cursor: getComputedStyle(b).cursor,
      }));
    });
    await page.unroute('**/api/admin/stats');
    await page.click('button:has-text("Làm Mới Số Liệu")');
    await page.waitForTimeout(400);

    results.checks.crawlerControls = {
      invalidModeResp,
      fullModalTitle,
      crawlerButtonsText,
      runningVisualStateLive,
      prewarmApiResp,
      runningVisualStateDeterministic,
    };

    // 3d. Movie Catalog CRUD, Search, Filter, Sorting & Pagination -> "Xem" -> Back Persistence
    // Filter tabs: Phim bộ -> Phim lẻ -> Tất cả
    await page.click('div[aria-label="Lọc theo định dạng phim"] button:has-text("Phim bộ")');
    await page.waitForTimeout(450);
    const tvFilterCount = await page.locator('table tbody tr').count();
    await page.click('div[aria-label="Lọc theo định dạng phim"] button:has-text("Phim lẻ")');
    await page.waitForTimeout(450);
    const movieFilterCount = await page.locator('table tbody tr').count();
    await page.click('div[aria-label="Lọc theo định dạng phim"] button:has-text("Tất cả")');
    await page.waitForTimeout(450);

    // Column sorting: Năm, Điểm, Tên A-Z, Mới cập nhật
    const sortChecks = {};
    for (const [key, label] of [
      ['year', 'Năm'],
      ['score', 'Điểm'],
      ['name_asc', 'Tên A-Z'],
      ['latest', 'Mới cập nhật'],
    ]) {
      await page.click(`div[aria-label="Sắp xếp danh sách phim"] button:has-text("${label}")`);
      await page.waitForTimeout(450);
      const rows = await page.evaluate(() =>
        Array.from(document.querySelectorAll('table tbody tr'))
          .slice(0, 5)
          .map((tr) => {
            const cells = Array.from(tr.querySelectorAll('td'));
            return {
              title: cells[0]?.innerText.split('\n')[0]?.trim(),
              year: cells[2]?.innerText.trim(),
              score: cells[3]?.innerText.trim(),
            };
          })
      );
      const ariaSorts = await page.evaluate(() =>
        Array.from(document.querySelectorAll('table thead th[aria-sort]')).map((th) => ({
          text: th.innerText.trim(),
          ariaSort: th.getAttribute('aria-sort'),
        }))
      );
      sortChecks[key] = { rows, ariaSorts };
    }

    // Pagination: switch to Page 2, click "Xem", then goBack() and verify Page 2 persisted!
    await page.click('button[aria-label="Trang 2"]');
    await page.waitForTimeout(500);
    const urlOnPage2 = page.url();
    const page2ActiveAttr = await page.getAttribute('button[aria-label="Trang 2"]', 'aria-current');
    await page.locator('table tbody tr').first().locator('button:has-text("Xem")').click();
    await page.waitForTimeout(700);
    const watchNavUrl = page.url();
    await page.goBack({ waitUntil: 'networkidle' });
    await page.waitForSelector('table tbody tr', { timeout: 10000 });
    await page.waitForTimeout(500);
    const urlAfterBack = page.url();
    const page2ActiveAfterBack = await page.getAttribute('button[aria-label="Trang 2"]', 'aria-current');

    // Return to Page 1 for CRUD
    await page.click('button[aria-label="Trang 1"]');
    await page.waitForTimeout(450);

    // Create Movie Modal validation -> valid creation
    await page.click('button:has-text("Thêm Phim Mới")');
    await page.waitForSelector('dialog[open]', { timeout: 5000 });

    // Test Tab focus trap inside Create Movie modal
    let crudEscapedTab = false;
    for (let i = 0; i < 20; i++) {
      await page.keyboard.press('Tab');
      const inside = await page.evaluate(() => {
        const d = document.querySelector('dialog[open]');
        return Boolean(d && d.contains(document.activeElement));
      });
      if (!inside) crudEscapedTab = true;
    }

    // Empty submit validation
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForSelector('#err-title-vi', { timeout: 3000 });
    const emptyCrudErrors = {
      titleVi: await page.textContent('#err-title-vi'),
      slug: await page.textContent('#err-slug'),
    };

    // Invalid slug validation
    await page.fill('#crud-title-vi', 'Phim Kiểm Thử V2');
    await page.fill('#crud-slug', 'INVALID SLUG!@#');
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForSelector('#err-slug', { timeout: 3000 });
    const invalidSlugError = await page.textContent('#err-slug');

    const sCrud = await saveScreenshot(page, `v2_admin_${PHASE}_04_crud_modal_desktop.png`, false);
    results.screenshots.push({ name: 'crud_modal_desktop', ...sCrud, caption: 'Create Movie modal with inline slug validation' });

    // Valid creation
    await page.fill('#crud-slug', 'audit-v2-test-movie');
    await page.fill('#crud-title-en', 'Audit V2 Test Movie');
    await page.fill('#crud-year', '2026');
    await page.fill('#crud-score', '9.2');
    await page.fill('#crud-stream', 'https://example.com/audit-v2/master.m3u8');
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 8000 });
    await page.waitForTimeout(500);

    // Search for newly created movie
    await page.fill('#admin-movie-search', 'audit-v2-test-movie');
    await page.waitForTimeout(500);
    const createdRowText = await page.textContent('table tbody tr');

    // Edit Movie Modal: update title, year, stream -> verify row updates & DB persists
    await page.locator('table tbody tr').first().locator('button:has-text("Sửa")').click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.waitForTimeout(350);
    const editSlugReadonly = await page.getAttribute('#crud-slug', 'readonly');
    await page.fill('#crud-title-vi', 'Phim Kiểm Thử V2 Đã Cập Nhật');
    await page.fill('#crud-year', '2025');
    await page.fill('#crud-stream', 'https://example.com/audit-v2/updated.m3u8');
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 8000 });
    await page.waitForTimeout(500);

    const updatedRowText = await page.textContent('table tbody tr');
    const detailAfterEdit = await page.evaluate(async () => {
      const r = await fetch('/api/movies/audit-v2-test-movie');
      return r.ok ? await r.json() : null;
    });

    // Delete Movie confirmation: Cancel -> verify still exists -> Confirm -> verify deleted
    await page.locator('table tbody tr').first().locator('button:has-text("Xóa")').click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Hủy bỏ")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    const existsAfterDeleteCancel = (await page.locator('table tbody tr').count()) === 1;

    await page.locator('table tbody tr').first().locator('button:has-text("Xóa")').click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa vĩnh viễn")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 8000 });
    await page.waitForTimeout(500);
    const emptyAfterDelete = await page.isVisible('text=Không tìm thấy phim phù hợp');

    // Clear search
    await page.click('button[aria-label="Xóa từ khóa tìm kiếm"]');
    await page.waitForTimeout(450);

    results.checks.movieCatalogCrud = {
      tvFilterCount,
      movieFilterCount,
      sortChecks,
      paginationPersistence: {
        urlOnPage2,
        page2ActiveAttr,
        watchNavUrl,
        urlAfterBack,
        page2ActiveAfterBack,
        persisted: page2ActiveAfterBack === 'page' && urlAfterBack.includes('page=2'),
      },
      crudModalFocusTrapEscaped: crudEscapedTab,
      emptyCrudErrors,
      invalidSlugError,
      createdFound: Boolean(createdRowText?.includes('Phim Kiểm Thử V2')),
      editSlugReadonly: editSlugReadonly !== null,
      updatedFound: Boolean(
        updatedRowText?.includes('Phim Kiểm Thử V2 Đã Cập Nhật') && updatedRowText?.includes('2025')
      ),
      updatedStreamPersisted: JSON.stringify(detailAfterEdit || '').includes('updated.m3u8'),
      deleteCancelPreserved: existsAfterDeleteCancel,
      deleteConfirmedRemoved: emptyAfterDelete,
    };

    // 3e. Task Terminal & Log Export
    const terminalSection = page.locator('section[aria-labelledby="admin-terminal-heading"]');
    const hasLogFilterControl =
      (await terminalSection.locator('input, select, button:has-text("Error"), button:has-text("Lọc")').count()) > 0;
    const autoScrollBtn = terminalSection.locator('button:has-text("Auto-scroll")');
    const autoScrollBefore = await autoScrollBtn.getAttribute('aria-pressed');
    await autoScrollBtn.click();
    const autoScrollAfter = await autoScrollBtn.getAttribute('aria-pressed');
    await autoScrollBtn.click(); // restore ON

    const downloadPromise = page.waitForEvent('download', { timeout: 8000 });
    await terminalSection.locator('button:has-text("Xuất tất cả")').click();
    const download = await downloadPromise;
    const exportPath = path.join(ARTIFACT_DIR, `exported_logs_${PHASE}.jsonl`);
    await download.saveAs(exportPath);
    const exportedContent = fs.readFileSync(exportPath, 'utf8').trim();
    const exportedLines = exportedContent ? exportedContent.split('\n') : [];
    const parsedLogsValid = exportedLines.every((line) => {
      try {
        const obj = JSON.parse(line);
        return typeof obj.id === 'number' && typeof obj.level === 'string' && typeof obj.message === 'string';
      } catch {
        return false;
      }
    });

    results.checks.taskTerminal = {
      hasLogFilterControl,
      autoScrollToggle: { before: autoScrollBefore, after: autoScrollAfter },
      suggestedFilename: download.suggestedFilename(),
      exportedLineCount: exportedLines.length,
      parsedLogsValid,
    };

    // =========================================================================
    // 4. RESPONSIVE, ACCESSIBILITY & TASTE SKILL 2.5 AUDIT (Desktop, Tablet, Mobile)
    // =========================================================================
    // 4a. Desktop 1440x900 full dashboard audit
    results.responsiveAudits.dashboardDesktop = await runVisualAndA11yAudit(page, 'dashboard_desktop_1440x900');

    // 4b. Tablet 768x1024
    await page.setViewportSize({ width: 768, height: 1024 });
    await page.waitForTimeout(400);
    results.responsiveAudits.dashboardTablet = await runVisualAndA11yAudit(page, 'dashboard_tablet_768x1024');
    const sTab = await saveScreenshot(page, `v2_admin_${PHASE}_05_dashboard_tablet_768x1024.png`, false);
    results.screenshots.push({ name: 'dashboard_tablet', ...sTab, caption: 'Admin dashboard tablet 768x1024 header and cards' });

    // 4c. Mobile 390x844 (Dashboard + Stacked Card View + Modal)
    await page.setViewportSize({ width: 390, height: 844 });
    await page.waitForTimeout(400);
    results.responsiveAudits.dashboardMobile = await runVisualAndA11yAudit(page, 'dashboard_mobile_390x844');
    const sMob = await saveScreenshot(page, `v2_admin_${PHASE}_06_dashboard_mobile_390x844.png`, false);
    results.screenshots.push({ name: 'dashboard_mobile', ...sMob, caption: 'Admin dashboard mobile 390x844 overview' });

    // Scroll to mobile movie stacked cards and capture
    await page.locator('#admin-movies-heading').scrollIntoViewIfNeeded();
    await page.waitForTimeout(300);
    const sMobCards = await saveScreenshot(page, `v2_admin_${PHASE}_07_mobile_cards_390x844.png`, false);
    results.screenshots.push({ name: 'mobile_cards', ...sMobCards, caption: 'Admin mobile 390x844 stacked movie cards view' });

    // Open Create modal on Mobile 390x844 to verify inputs >= 16px and zero overflow
    await page.click('button:has-text("Thêm Phim Mới")');
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.waitForTimeout(250);
    results.responsiveAudits.crudModalMobile = await runVisualAndA11yAudit(page, 'crud_modal_mobile_390x844');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });

    // Check Logout at Desktop 1440x900 (verify 0 post-logout 401 errors)
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.waitForTimeout(250);
    tracking401AfterLogout = true;
    await page.click('button:has-text("Đăng xuất")');
    await page.waitForSelector('#admin-password', { timeout: 8000 });
    await page.waitForTimeout(3200); // Wait past 2s log poll cycle to confirm zero post-logout 401!
    tracking401AfterLogout = false;

    const storageAfterLogout = await page.evaluate(() => ({
      sessionFlag: sessionStorage.getItem('bofilm_admin_authenticated'),
      legacyToken: sessionStorage.getItem('bofilm_admin_token'),
    }));

    // Login mobile audit at 390x844
    await page.setViewportSize({ width: 390, height: 844 });
    await page.waitForTimeout(250);
    results.responsiveAudits.loginMobile = await runVisualAndA11yAudit(page, 'login_mobile_390x844');
    const sLoginMob = await saveScreenshot(page, `v2_admin_${PHASE}_08_login_mobile_390x844.png`, false);
    results.screenshots.push({ name: 'login_mobile', ...sLoginMob, caption: 'Admin login gate mobile 390x844' });

    // =========================================================================
    // 5. BRUTE-FORCE RATE LIMIT (5x wrong password -> 429) AT END OF RUN
    // =========================================================================
    await page.setViewportSize({ width: 1440, height: 900 });
    const bruteForceStatuses = [];
    for (let attempt = 1; attempt <= 6; attempt++) {
      await page.fill('#admin-password', `BruteWrongPass_${attempt}!`);
      const respPromise = page.waitForResponse((r) => r.url().includes('/api/admin/login'));
      await page.click('button[type="submit"]');
      const resp = await respPromise;
      const retryAfter = resp.headers()['retry-after'] || null;
      bruteForceStatuses.push({ attempt, status: resp.status(), retryAfter });
      await page.waitForTimeout(150);
    }
    const lockoutAlertText = await page.textContent('#admin-auth-error');
    const s429 = await saveScreenshot(page, `v2_admin_${PHASE}_09_rate_limit_429.png`, false);
    results.screenshots.push({ name: 'rate_limit_429', ...s429, caption: 'Admin login 429 rate-limit lockout alert' });

    results.checks.logoutAndRateLimit = {
      postLogout401Count: postLogout401s.length,
      postLogout401s,
      storageClearedAfterLogout:
        storageAfterLogout.sessionFlag === null && storageAfterLogout.legacyToken === null,
      bruteForceStatuses,
      hit429: bruteForceStatuses.some((b) => b.status === 429),
      lockoutAlertText: lockoutAlertText?.trim(),
    };
  } finally {
    if (browser) {
      await browser.close().catch(() => {});
    }
    if (backendProc && !backendProc.killed) {
      backendProc.kill('SIGTERM');
      await new Promise((r) => setTimeout(r, 400));
      try {
        process.kill(backendProc.pid, 'SIGKILL');
      } catch {}
    }
    cleanTmp();
    results.dbIntegrity.after = {
      moviesDb: fileDigest(REAL_MOVIES_DB),
      film4kDb: fileDigest(REAL_FILM4K_DB),
    };
    results.dbIntegrity.intact =
      results.dbIntegrity.before.moviesDb.sha256 === results.dbIntegrity.after.moviesDb.sha256 &&
      results.dbIntegrity.before.film4kDb.sha256 === results.dbIntegrity.after.film4kDb.sha256;

    const outJson = path.join(ARTIFACT_DIR, `telemetry_${PHASE}.json`);
    fs.writeFileSync(outJson, JSON.stringify(results, null, 2), 'utf8');
    console.log(JSON.stringify({ ok: true, outJson, dbIntact: results.dbIntegrity.intact, screenshots: results.screenshots.length }, null, 2));
  }
}

main().catch((err) => {
  console.error('AUDIT_FATAL:', err);
  process.exit(1);
});
