// /Users/kuminhdey/Downloads/webproxy/docs/audit_artifacts/v2_admin/run_admin_v2_phase_b.mjs
// Phase B Post-Optimization Live Playwright Re-Verification & Before/After Benchmark for Admin Panel (/admin)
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

const PORT = Number(process.env.AUDIT_PORT || 18102);
const BASE_URL = `http://127.0.0.1:${PORT}`;
const ADMIN_PASSWORD = process.env.ADMIN_PASSWORD || 'AuditAdminPass2026!';
const BACKEND_BIN =
  process.env.BACKEND_BIN || path.join(REPO_ROOT, 'target', 'release', 'webproxy_backend');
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
  // Read-only copy of movies.db into /tmp so real movies.db is NEVER mutated
  fs.copyFileSync(REAL_MOVIES_DB, TMP_DB);

  // Add 30 synthetic movies in isolated /tmp DB for rich pagination (47 movies total -> 2 pages at limit=25)
  const inserts = [];
  for (let i = 1; i <= 30; i++) {
    const slug = `v2-paginated-movie-${String(i).padStart(2, '0')}`;
    const isTv = i % 2 === 0;
    const year = 2000 + (i % 26);
    const score = Number((5.2 + (i % 5) * 0.9).toFixed(1));
    const titleVi = isTv
      ? `Phim Bộ Kiểm Thử ${String(i).padStart(2, '0')}`
      : `Phim Lẻ Kiểm Thử ${String(i).padStart(2, '0')}`;
    const titleEn = `Paginated Audit Title ${String(i).padStart(2, '0')}`;
    const genresJson = JSON.stringify(
      isTv ? ['Chính Kịch', 'Tâm Lý'] : ['Hành Động', 'Khoa Học Viễn Tưởng']
    );
    inserts.push(
      `INSERT OR IGNORE INTO movies (slug, movie_type, title_vi, title_en, search_text, year, quality, score, genres_json, country, poster, backdrop, overview, total_episodes, stream) VALUES ('${slug}', '${isTv ? 'tv' : 'movie'}', '${titleVi}', '${titleEn}', '${titleVi.toLowerCase()} ${titleEn.toLowerCase()} ${slug}', ${year}, 'FHD', ${score}, '${genresJson}', 'Âu Mỹ', '/logo-64.png', '/logo-64.png', 'Mô tả phim kiểm thử ${i}', ${isTv ? 12 : 1}, 'https://example.com/${slug}/master.m3u8');`
    );
  }
  execFileSync('/usr/bin/sqlite3', [TMP_DB, inserts.join('\n')], { stdio: 'pipe' });

  // Pre-seed two cached M3U8 playlists on /tmp/audit_v2_playlists_18102
  for (const slug of ['arsenal-military-academy', 'desire']) {
    fs.mkdirSync(path.join(TMP_PLAYLISTS, slug), { recursive: true });
    fs.writeFileSync(
      path.join(TMP_PLAYLISTS, slug, 'master.m3u8'),
      '#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1920x1080\nv0.m3u8\n',
      'utf8'
    );
    fs.writeFileSync(
      path.join(TMP_PLAYLISTS, slug, 'v0.m3u8'),
      '#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\nhttps://cdn.example/seg0.ts\n#EXT-X-ENDLIST\n',
      'utf8'
    );
  }
}

async function waitForHealth(url, timeoutMs = 20000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(url);
      if (res.ok) return true;
    } catch {}
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`Backend not healthy at ${url} within ${timeoutMs}ms`);
}

async function saveScreenshot(page, filename, fullPage = false) {
  const brainPath = path.join(BRAIN_DIR, filename);
  const repoPath = path.join(ARTIFACT_DIR, filename);
  await page.screenshot({ path: brainPath, fullPage });
  fs.copyFileSync(brainPath, repoPath);
  return { brainPath, repoPath };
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

async function measurePageLoad(page, url, waitSelector, extraSettleMs = 1500) {
  let navCount = 0;
  const localAssets = [];
  const onNav = (frame) => {
    if (frame === page.mainFrame()) navCount++;
  };
  const onResp = async (res) => {
    const rUrl = res.url();
    if (!rUrl.startsWith(BASE_URL)) return;
    const req = res.request();
    const hdrs = await res.allHeaders().catch(() => ({}));
    const bodyBuf = await res.body().catch(() => null);
    const contentLenHeader = hdrs['content-length'] ? Number(hdrs['content-length']) : null;
    localAssets.push({
      url: rUrl.replace(BASE_URL, ''),
      type: req.resourceType(),
      status: res.status(),
      contentEncoding: hdrs['content-encoding'] || null,
      cacheControl: hdrs['cache-control'] || null,
      serverTiming: hdrs['server-timing'] || null,
      contentLengthHeader: contentLenHeader,
      decodedBytes: bodyBuf ? bodyBuf.length : 0,
    });
  };
  page.on('framenavigated', onNav);
  page.on('response', onResp);

  const wallStart = Date.now();
  await page.goto(url, { waitUntil: 'networkidle' });
  await page.waitForSelector(waitSelector, { timeout: 10000 });
  // Wait to ensure SW registration completes and verify zero mid-load SW reload!
  await page.waitForTimeout(extraSettleMs);
  const wallMs = Date.now() - wallStart;

  page.off('framenavigated', onNav);
  page.off('response', onResp);

  const perf = await page.evaluate(() => {
    const nav = performance.getEntriesByType('navigation')[0];
    const paints = performance.getEntriesByType('paint');
    const fcp = paints.find((p) => p.name === 'first-contentful-paint');
    const resources = performance.getEntriesByType('resource').map((r) => ({
      url: r.name.replace(location.origin, ''),
      initiatorType: r.initiatorType,
      transferSize: r.transferSize,
      encodedBodySize: r.encodedBodySize,
      decodedBodySize: r.decodedBodySize,
      duration: Number(r.duration.toFixed(2)),
    }));
    const jsRes = resources.filter((r) => r.url.endsWith('.js') && !r.url.includes('sw.js'));
    const cssRes = resources.filter((r) => r.url.endsWith('.css'));
    return {
      ttfb: nav ? Number((nav.responseStart - nav.requestStart).toFixed(2)) : null,
      domContentLoaded: nav ? Number(nav.domContentLoadedEventEnd.toFixed(2)) : null,
      loadEventEnd: nav ? Number(nav.loadEventEnd.toFixed(2)) : null,
      fcp: fcp ? Number(fcp.startTime.toFixed(1)) : null,
      lcp: window.__AUDIT_LCP__ != null ? Number(window.__AUDIT_LCP__.toFixed(1)) : null,
      cls: window.__AUDIT_CLS__ != null ? Number(window.__AUDIT_CLS__.toFixed(4)) : 0,
      docEncodedBytes: nav ? nav.encodedBodySize : 0,
      docDecodedBytes: nav ? nav.decodedBodySize : 0,
      jsBundleCount: jsRes.length,
      jsBytesEncoded: jsRes.reduce((a, b) => a + (b.encodedBodySize || 0), 0),
      jsBytesDecoded: jsRes.reduce((a, b) => a + (b.decodedBodySize || 0), 0),
      cssBytesEncoded: cssRes.reduce((a, b) => a + (b.encodedBodySize || 0), 0),
      cssBytesDecoded: cssRes.reduce((a, b) => a + (b.decodedBodySize || 0), 0),
      totalEncodedBytes:
        (nav ? nav.encodedBodySize : 0) + resources.reduce((a, b) => a + (b.encodedBodySize || 0), 0),
      totalDecodedBytes:
        (nav ? nav.decodedBodySize : 0) + resources.reduce((a, b) => a + (b.decodedBodySize || 0), 0),
      jsRes,
      cssRes,
    };
  });

  // Merge header metadata onto jsRes
  const jsAssets = perf.jsRes.map((r) => {
    const match = localAssets.find((a) => a.url === r.url);
    return {
      url: r.url,
      transferSize: r.transferSize,
      encodedBytes: r.encodedBodySize,
      decodedBytes: r.decodedBodySize,
      contentEncoding: match?.contentEncoding || null,
      cacheControl: match?.cacheControl || null,
      status: match?.status || null,
    };
  });
  const jsBytesTransferred = perf.jsRes.reduce((a, b) => a + (b.transferSize || 0), 0);
  const cssBytesTransferred = perf.cssRes.reduce((a, b) => a + (b.transferSize || 0), 0);
  const docAsset = localAssets.find((a) => a.type === 'document') || null;
  const compressedLocal = localAssets.filter((a) => a.contentEncoding);

  return {
    url,
    wallMs,
    navigationCount: navCount,
    swReloadDetected: navCount > 1,
    ttfb: perf.ttfb,
    domContentLoaded: perf.domContentLoaded,
    loadEventEnd: perf.loadEventEnd,
    fcp: perf.fcp,
    lcp: perf.lcp,
    cls: perf.cls,
    docEncodedBytes: perf.docEncodedBytes,
    docDecodedBytes: perf.docDecodedBytes,
    docContentEncoding: docAsset?.contentEncoding || null,
    docCacheControl: docAsset?.cacheControl || null,
    jsBundleCount: perf.jsBundleCount,
    jsBytesTransferred,
    jsBytesEncoded: perf.jsBytesEncoded,
    jsBytesDecoded: perf.jsBytesDecoded,
    cssBytesTransferred,
    cssBytesEncoded: perf.cssBytesEncoded,
    cssBytesDecoded: perf.cssBytesDecoded,
    totalEncodedBytes: perf.totalEncodedBytes,
    totalDecodedBytes: perf.totalDecodedBytes,
    hasLocalCompression: compressedLocal.length > 0,
    localCompressedCount: compressedLocal.length,
    localTransferCount: localAssets.length,
    jsAssets,
  };
}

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
      let acc = { r: 6, g: 11, b: 5, a: 1 };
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
    const horizontalOverflowPx = Math.max(0, document.documentElement.scrollWidth - vw);

    const purpleElements = [];
    const emojiHits = [];
    const backtickHits = [];
    const macosDotCandidates = [];
    const emojiRegex = /\p{Extended_Pictographic}/u;

    const allEls = Array.from(document.querySelectorAll('*'));
    for (const el of allEls) {
      if (!isVisible(el)) continue;
      const cs = getComputedStyle(el);
      const fg = parseRgb(cs.color);
      const bg = parseRgb(cs.backgroundColor);
      const bc = parseRgb(cs.borderTopColor);
      if (isPurpleOrViolet(fg) || isPurpleOrViolet(bg) || isPurpleOrViolet(bc)) {
        purpleElements.push({ el: describeEl(el), color: cs.color, bg: cs.backgroundColor });
      }
      for (const node of el.childNodes) {
        if (node.nodeType === Node.TEXT_NODE && node.nodeValue) {
          const val = node.nodeValue;
          if (emojiRegex.test(val)) {
            emojiHits.push({ el: describeEl(el), text: val.trim().slice(0, 60) });
          }
          if (val.includes('`') && !el.closest('[role="log"]')) {
            backtickHits.push({ el: describeEl(el), text: val.trim().slice(0, 80) });
          }
        }
      }
      const rect = el.getBoundingClientRect();
      if (
        rect.width >= 8 &&
        rect.width <= 16 &&
        rect.height >= 8 &&
        rect.height <= 16 &&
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

    const contrastFailures = [];
    let contrastChecked = 0;
    for (const el of allEls) {
      if (!isVisible(el)) continue;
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

    const interactive = Array.from(
      document.querySelectorAll('button, a, input:not([type="hidden"]), select, textarea')
    ).filter(isVisible);
    const touchFailures44 = [];
    const mobileSmallInputs = [];
    const unnamedControls = [];
    for (const el of interactive) {
      const rect = el.getBoundingClientRect();
      const w = Math.round(rect.width * 10) / 10;
      const h = Math.round(rect.height * 10) / 10;
      if (w < 44 || h < 44) {
        touchFailures44.push({ el: describeEl(el), w, h });
      }
      if (['INPUT', 'SELECT', 'TEXTAREA'].includes(el.tagName)) {
        const fsPx = parseFloat(getComputedStyle(el).fontSize);
        if (vw <= 480 && fsPx < 16) {
          mobileSmallInputs.push({ el: describeEl(el), fontSize: fsPx });
        }
      }
      const accessibleName = (
        el.getAttribute('aria-label') ||
        el.getAttribute('title') ||
        el.innerText ||
        (el.id && document.querySelector(`label[for="${el.id}"]`)?.textContent) ||
        ''
      ).trim();
      if (!accessibleName) {
        unnamedControls.push(describeEl(el));
      }
    }

    const headerEl = document.querySelector('header');
    const headerRect = headerEl ? headerEl.getBoundingClientRect() : null;
    const headerBg = headerEl ? getComputedStyle(headerEl).backgroundColor : null;
    const statCards = Array.from(
      document.querySelectorAll('section[aria-label="Chỉ số vận hành thời gian thực"] > div')
    ).map((card, idx) => {
      const r = card.getBoundingClientRect();
      return {
        index: idx + 1,
        width: Math.round(r.width),
        height: Math.round(r.height),
        overflowsViewport: r.right > vw + 1,
      };
    });

    const desktopTableVisible = Boolean(
      document.querySelector('table') && isVisible(document.querySelector('table'))
    );
    const mobileListEl = document.querySelector('[role="list"][aria-label*="di động"]');
    const mobileCardsVisible = Boolean(mobileListEl && isVisible(mobileListEl));
    const mobileCardCount = mobileListEl ? mobileListEl.querySelectorAll('article').length : 0;

    return {
      label: viewLabel,
      viewport: { vw, vh },
      horizontalOverflowPx,
      purpleCount: purpleElements.length,
      emojiCount: emojiHits.length,
      macosDotCount: macosDotCandidates.length,
      backtickCount: backtickHits.length,
      backtickHits: backtickHits.slice(0, 10),
      contrastChecked,
      contrastFailureCount: contrastFailures.length,
      contrastFailures: contrastFailures.slice(0, 10),
      interactiveCount: interactive.length,
      touchFailures44Count: touchFailures44.length,
      touchFailures44: touchFailures44.slice(0, 10),
      mobileSmallInputs,
      unnamedControls,
      headerHeight: headerRect ? Math.round(headerRect.height) : null,
      headerBottom: headerRect ? Math.round(headerRect.bottom) : null,
      headerBg,
      statCards,
      desktopTableVisible,
      mobileCardsVisible,
      mobileCardCount,
    };
  }, label);
}

async function main() {
  const results = {
    phase: 'phase_b_after_optimization',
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
      intact: false,
    },
    consoleErrors: [],
    pageErrors: [],
    screenshots: [],
    performance: {},
    admFixVerifications: {},
    checks: {},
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

    await waitForHealth(`${BASE_URL}/api/health/live`, 20000);

    // Direct curl-equivalent header verification for ADM-03 / BE-02
    const htmlResp = await fetch(`${BASE_URL}/admin`, {
      headers: { 'Accept-Encoding': 'br, gzip, deflate' },
    });
    const assetsDir = path.join(STATIC_DIR, 'assets');
    const adminJsFile = fs
      .readdirSync(assetsDir)
      .find((f) => f.startsWith('AdminDashboard-') && f.endsWith('.js'));
    const jsResp = adminJsFile
      ? await fetch(`${BASE_URL}/assets/${adminJsFile}`, {
          headers: { 'Accept-Encoding': 'br, gzip, deflate' },
        })
      : null;

    results.admFixVerifications.adm03Headers = {
      adminHtml: {
        status: htmlResp.status,
        contentEncoding: htmlResp.headers.get('content-encoding'),
        cacheControl: htmlResp.headers.get('cache-control'),
      },
      adminJsChunk: jsResp
        ? {
            file: adminJsFile,
            status: jsResp.status,
            contentEncoding: jsResp.headers.get('content-encoding'),
            cacheControl: jsResp.headers.get('cache-control'),
          }
        : null,
    };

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
    let trackingLoginStatsCalls = false;
    let statsCallsDuringLogin = 0;

    page.on('console', (msg) => {
      if (msg.type() === 'error') results.consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => {
      results.pageErrors.push(err.message);
    });
    page.on('request', (req) => {
      if (trackingLoginStatsCalls && req.url().includes('/api/admin/stats')) {
        statsCallsDuringLogin++;
      }
    });
    page.on('response', (res) => {
      if (tracking401AfterLogout && res.url().includes('/api/admin/') && res.status() === 401) {
        postLogout401s.push({ url: res.url(), status: res.status() });
      }
    });

    // =========================================================================
    // 1. COLD /admin LOAD BENCHMARK (ADM-02 SW reload check + ADM-03 compression)
    // =========================================================================
    results.performance.adminLoginCold1440 = await measurePageLoad(
      page,
      `${BASE_URL}/admin`,
      '#admin-password',
      1800
    );
    results.admFixVerifications.adm02SwFirstVisitGuard = {
      navigationCount: results.performance.adminLoginCold1440.navigationCount,
      swReloadDetected: results.performance.adminLoginCold1440.swReloadDetected,
      jsBundleCount: results.performance.adminLoginCold1440.jsBundleCount,
      jsBytesEncoded: results.performance.adminLoginCold1440.jsBytesEncoded,
      jsBytesDecoded: results.performance.adminLoginCold1440.jsBytesDecoded,
      pass:
        results.performance.adminLoginCold1440.navigationCount === 1 &&
        !results.performance.adminLoginCold1440.swReloadDetected,
    };

    results.responsiveAudits.loginDesktop = await runVisualAndA11yAudit(page, 'login_desktop_1440x900');
    const s1 = await saveScreenshot(page, 'phase_b_01_login_desktop_1440x900.png', false);
    results.screenshots.push({ name: 'login_desktop', ...s1, caption: 'Phase B admin login gate desktop 1440x900' });

    // 1a. Auth UX checks
    const unauthStatsStatus = await page.evaluate(async () => {
      const r = await fetch('/api/admin/stats', { credentials: 'include' });
      return r.status;
    });
    await page.click('button[type="submit"]');
    await page.waitForSelector('#admin-auth-error[role="alert"]', { timeout: 5000 });
    const emptySubmitAlert = (await page.textContent('#admin-auth-error'))?.trim();

    const eyeBtn = page.locator('button[aria-controls="admin-password"]');
    const eyeBox = await eyeBtn.boundingBox();
    await eyeBtn.click();
    const typeRevealed = await page.getAttribute('#admin-password', 'type');
    await eyeBtn.click();
    const typeMasked = await page.getAttribute('#admin-password', 'type');

    await page.fill('#admin-password', 'WrongPassPhaseB!');
    await page.click('button[type="submit"]');
    await page.waitForFunction(
      () => {
        const el = document.querySelector('#admin-auth-error');
        return el && el.textContent && !el.textContent.includes('Vui lòng nhập');
      },
      { timeout: 5000 }
    );
    const wrongPassAlert = (await page.textContent('#admin-auth-error'))?.trim();

    // 1b. Enter login + ADM-06 single stats fetch verification
    trackingLoginStatsCalls = true;
    statsCallsDuringLogin = 0;
    await page.fill('#admin-password', ADMIN_PASSWORD);
    await page.locator('#admin-password').press('Enter');
    await page.waitForSelector('h1:has-text("Bảng Điều Khiển Quản Trị")', { timeout: 10000 });
    await page.waitForSelector('table tbody tr', { timeout: 10000 });
    await page.waitForTimeout(800);
    trackingLoginStatsCalls = false;

    const contextCookies = await context.cookies();
    const sessionCookie = contextCookies.find((c) => c.name === 'bofilm_admin_session') || null;
    const storageCheck = await page.evaluate(() => {
      const s = {};
      for (let i = 0; i < sessionStorage.length; i++) {
        const k = sessionStorage.key(i);
        s[k] = sessionStorage.getItem(k);
      }
      return { sessionStorage: s, documentCookie: document.cookie };
    });

    results.admFixVerifications.adm06NoDoubleStatsOnLogin = {
      statsCallsDuringLogin,
      pass: statsCallsDuringLogin <= 1,
      hasRawTokenInStorage:
        Boolean(storageCheck.sessionStorage.bofilm_admin_token) ||
        Object.values(storageCheck.sessionStorage).some((v) => String(v).includes('adm_')),
      cookieHttpOnly: Boolean(sessionCookie?.httpOnly),
      cookieSameSite: sessionCookie?.sameSite || null,
    };

    // =========================================================================
    // 2. WARM /admin AUTHENTICATED RELOAD BENCHMARK + API HEADERS
    // =========================================================================
    results.performance.adminDashboardWarm1440 = await measurePageLoad(
      page,
      `${BASE_URL}/admin`,
      'table tbody tr',
      900
    );

    const apiTelemetry = await page.evaluate(async () => {
      const t0 = performance.now();
      const sRes = await fetch('/api/admin/stats', { credentials: 'include', cache: 'no-store' });
      const statsData = await sRes.json();
      const statsMs = Number((performance.now() - t0).toFixed(2));

      const t1 = performance.now();
      const mRes = await fetch('/api/admin/movies?page=1&limit=25&sort=latest', {
        credentials: 'include',
        cache: 'no-store',
      });
      const moviesData = await mRes.json();
      const moviesMs = Number((performance.now() - t1).toFixed(2));

      return {
        stats: {
          status: sRes.status,
          ms: statsMs,
          cacheControl: sRes.headers.get('cache-control'),
          contentEncoding: sRes.headers.get('content-encoding'),
          data: statsData,
        },
        movies: {
          status: mRes.status,
          ms: moviesMs,
          cacheControl: mRes.headers.get('cache-control'),
          contentEncoding: mRes.headers.get('content-encoding'),
          total: moviesData.total,
        },
      };
    });
    results.performance.adminApiTelemetry = {
      statsStatus: apiTelemetry.stats.status,
      statsMs: apiTelemetry.stats.ms,
      statsCacheControl: apiTelemetry.stats.cacheControl,
      statsContentEncoding: apiTelemetry.stats.contentEncoding,
      moviesStatus: apiTelemetry.movies.status,
      moviesMs: apiTelemetry.movies.ms,
      moviesCacheControl: apiTelemetry.movies.cacheControl,
      moviesContentEncoding: apiTelemetry.movies.contentEncoding,
      totalMovies: apiTelemetry.movies.total,
    };
    results.admFixVerifications.adm03AdminApiNoStore = {
      statsCacheControl: apiTelemetry.stats.cacheControl,
      moviesCacheControl: apiTelemetry.movies.cacheControl,
      pass:
        String(apiTelemetry.stats.cacheControl).includes('no-store') &&
        String(apiTelemetry.movies.cacheControl).includes('no-store'),
    };

    const s2 = await saveScreenshot(page, 'phase_b_02_dashboard_desktop_1440x900.png', false);
    results.screenshots.push({ name: 'dashboard_desktop', ...s2, caption: 'Phase B admin dashboard desktop 1440x900' });

    // 2b. AdminClock isolation + Stats Cards verification
    const clockIsolation = await page.evaluate(async () => {
      const clockEl = document.querySelector('[aria-label^="Đồng hồ hệ thống:"]');
      const tbody = document.querySelector('table tbody');
      if (!clockEl || !tbody) return { ok: false };
      const t0 = clockEl.textContent?.trim();
      let tbodyMutations = 0;
      const obs = new MutationObserver((m) => (tbodyMutations += m.length));
      obs.observe(tbody, { childList: true, subtree: true, attributes: true, characterData: true });
      await new Promise((r) => setTimeout(r, 2300));
      obs.disconnect();
      const t1 = clockEl.textContent?.trim();
      return { ok: t0 !== t1 && tbodyMutations === 0, t0, t1, tbodyMutations };
    });

    const statsCardTexts = await page.evaluate(() =>
      Array.from(document.querySelectorAll('section[aria-label="Chỉ số vận hành thời gian thực"] > div')).map((c) =>
        c.innerText.replace(/\s+/g, ' ').trim()
      )
    );

    results.checks.authAndStats = {
      unauthStatsStatus,
      emptySubmitAlert,
      eyeTogglePass44: Boolean(eyeBox && eyeBox.width >= 44 && eyeBox.height >= 44),
      eyeToggleTypes: { typeRevealed, typeMasked },
      wrongPassAlert,
      cookieHttpOnly: Boolean(sessionCookie?.httpOnly),
      cookieSameSite: sessionCookie?.sameSite || null,
      reloadPersisted: await page.isVisible('h1:has-text("Bảng Điều Khiển Quản Trị")'),
      clockIsolation,
      dbSizeBytes: apiTelemetry.stats.data?.disk_usage?.database_bytes,
      dbSizePositive: (apiTelemetry.stats.data?.disk_usage?.database_bytes || 0) > 0,
      cachedM3u8Count: apiTelemetry.stats.data?.cached_m3u8_count,
      hasHourlyCopy: statsCardTexts.some((t) => t.includes('mỗi 1 giờ')),
    };

    // =========================================================================
    // 3. REAL-USER ADMIN OPERATIONS + ADM-04/05/07 VERIFICATION
    // =========================================================================
    // 3a. Search pre-seeded cached slug -> verify badge -> test ADM-05 Tab trap in AdminConfirmDialog
    await page.fill('#admin-movie-search', 'arsenal-military-academy');
    await page.waitForTimeout(500);
    const seededRowText = await page.textContent('table tbody tr');
    const clearBtn = page.locator('table tbody tr').first().locator('button:has-text("Xóa Cache")');
    await clearBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });

    // ADM-05 Tab & Shift+Tab trap check inside AdminConfirmDialog
    const confirmTabLoop = [];
    for (let i = 0; i < 6; i++) {
      await page.keyboard.press('Tab');
      const inside = await page.evaluate(() => {
        const d = document.querySelector('dialog[open]');
        return Boolean(d && d.contains(document.activeElement));
      });
      confirmTabLoop.push(inside);
    }
    const confirmShiftTabLoop = [];
    for (let i = 0; i < 4; i++) {
      await page.keyboard.press('Shift+Tab');
      const inside = await page.evaluate(() => {
        const d = document.querySelector('dialog[open]');
        return Boolean(d && d.contains(document.activeElement));
      });
      confirmShiftTabLoop.push(inside);
    }
    await page.click('dialog[open] button:has-text("Hủy bỏ")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });

    // Simulated HTTP 500 on per-movie cache clear -> Red alert Toast below header
    await page.route('**/api/admin/cache/clear/arsenal-military-academy', async (route) => {
      await route.fulfill({
        status: 500,
        contentType: 'application/json',
        body: JSON.stringify({ success: false, error: 'Simulated EACCES disk failure' }),
      });
    });
    await clearBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa cache phim này")');
    await page.waitForSelector('div[role="alert"].fixed', { timeout: 5000 });
    await page.waitForTimeout(200);
    const desktopErrorToast = await page.evaluate(() => {
      const t = document.querySelector('div[role="alert"].fixed');
      const h = document.querySelector('header');
      if (!t || !h) return { found: false };
      const tr = t.getBoundingClientRect();
      const hr = h.getBoundingClientRect();
      return {
        found: true,
        role: t.getAttribute('role'),
        text: t.innerText.trim(),
        isRed: t.className.includes('border-red') || t.className.includes('bg-[#170a0a]'),
        isFalseGreen: t.className.includes('border-lime'),
        toastTop: Math.round(tr.top),
        headerBottom: Math.round(hr.bottom),
        belowHeader: tr.top >= hr.bottom,
      };
    });
    const s3 = await saveScreenshot(page, 'phase_b_03_error_toast_500_desktop.png', false);
    results.screenshots.push({ name: 'error_toast_500', ...s3, caption: 'Phase B red error toast on simulated 500' });
    if (await page.isVisible('dialog[open]')) {
      await page.click('dialog[open] button:has-text("Hủy bỏ")');
      await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    }
    await page.unroute('**/api/admin/cache/clear/arsenal-military-academy');

    // Real per-movie cache clear
    await clearBtn.click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa cache phim này")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    await page.waitForTimeout(450);
    const badgeAfterClear = await page.textContent('table tbody tr');
    const arsenalDeleted = !fs.existsSync(path.join(TMP_PLAYLISTS, 'arsenal-military-academy'));
    await page.click('button[aria-label="Xóa từ khóa tìm kiếm"]');
    await page.waitForTimeout(450);

    // Global cache clear
    await page.click('button:has-text("Xóa Toàn Bộ Cache M3U8")');
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa toàn bộ cache")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    await page.waitForTimeout(450);
    const remainingCacheDirs = fs.existsSync(TMP_PLAYLISTS)
      ? fs.readdirSync(TMP_PLAYLISTS).filter((f) => fs.statSync(path.join(TMP_PLAYLISTS, f)).isDirectory()).length
      : 0;

    // 3b. Crawler Controls (invalid mode 400, latest/warmup, deterministic running disabled states, stop)
    const invalidMode = await page.evaluate(async () => {
      const r = await fetch('/api/admin/crawler/trigger', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ mode: 'invalid_mode_xyz' }),
      });
      return { status: r.status, body: await r.json().catch(() => null) };
    });

    await page.locator('section[aria-labelledby="crawler-controls-heading"] button').first().click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Hủy bỏ")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });

    const latestResp = await page.evaluate(async () => {
      const r = await fetch('/api/admin/crawler/trigger', {
        method: 'POST',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ mode: 'latest' }),
      });
      return { status: r.status, body: await r.json().catch(() => null) };
    });
    await page.evaluate(async () => {
      await fetch('/api/admin/crawler/stop', { method: 'POST', credentials: 'include' });
    });

    await page.route('**/api/admin/stats', async (route) => {
      const resp = await route.fetch();
      const json = await resp.json();
      json.crawler_is_running = true;
      json.crawler_progress_percent = 55;
      json.crawler_processed = 20;
      json.crawler_total = 47;
      await route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(json) });
    });
    await page.click('button:has-text("Làm Mới Số Liệu")');
    await page.waitForTimeout(450);
    const disabledWhileRunning = await page.evaluate(() =>
      Array.from(document.querySelectorAll('section[aria-labelledby="crawler-controls-heading"] button')).map((b) => ({
        text: b.innerText.trim(),
        disabled: b.disabled,
        opacity: getComputedStyle(b).opacity,
      }))
    );
    await page.unroute('**/api/admin/stats');
    await page.click('button:has-text("Làm Mới Số Liệu")');
    await page.waitForTimeout(350);

    // 3c. Sorting + Pagination Page 2 -> Xem -> Back persistence + CRUD + ADM-05 modal trap + ADM-07 backticks
    const sortResults = {};
    for (const [k, label] of [
      ['year', 'Năm'],
      ['score', 'Điểm'],
      ['name_asc', 'Tên A-Z'],
      ['latest', 'Mới cập nhật'],
    ]) {
      await page.click(`div[aria-label="Sắp xếp danh sách phim"] button:has-text("${label}")`);
      await page.waitForTimeout(450);
      sortResults[k] = await page.evaluate(() =>
        Array.from(document.querySelectorAll('table tbody tr'))
          .slice(0, 3)
          .map((tr) => tr.querySelectorAll('td')[0]?.innerText.split('\n')[0]?.trim())
      );
    }

    await page.click('button[aria-label="Trang 2"]');
    await page.waitForTimeout(500);
    await page.locator('table tbody tr').first().locator('button:has-text("Xem")').click();
    await page.waitForTimeout(600);
    await page.goBack({ waitUntil: 'networkidle' });
    await page.waitForSelector('table tbody tr', { timeout: 10000 });
    await page.waitForTimeout(450);
    const backUrl = page.url();
    const backPage2Active = await page.getAttribute('button[aria-label="Trang 2"]', 'aria-current');
    await page.click('button[aria-label="Trang 1"]');
    await page.waitForTimeout(450);

    // Create Movie modal: ADM-05 Tab trap + ADM-07 backticks + validation + Create -> Edit -> Delete
    await page.click('button:has-text("Thêm Phim Mới")');
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    const modalBackticks = await page.evaluate(() => {
      const d = document.querySelector('dialog[open]');
      return d ? (d.innerText.match(/`/g) || []).length : -1;
    });

    const crudTabLoop = [];
    for (let i = 0; i < 20; i++) {
      await page.keyboard.press('Tab');
      const inside = await page.evaluate(() => {
        const d = document.querySelector('dialog[open]');
        return Boolean(d && d.contains(document.activeElement));
      });
      crudTabLoop.push(inside);
    }
    const crudShiftTabLoop = [];
    for (let i = 0; i < 6; i++) {
      await page.keyboard.press('Shift+Tab');
      const inside = await page.evaluate(() => {
        const d = document.querySelector('dialog[open]');
        return Boolean(d && d.contains(document.activeElement));
      });
      crudShiftTabLoop.push(inside);
    }

    // Empty + invalid slug validation
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForSelector('#err-title-vi', { timeout: 3000 });
    await page.fill('#crud-title-vi', 'Phim Kiểm Thử Phase B');
    await page.fill('#crud-slug', 'INVALID SLUG!!');
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForSelector('#err-slug', { timeout: 3000 });
    const slugErr = (await page.textContent('#err-slug'))?.trim();

    // Create valid movie
    await page.fill('#crud-slug', 'bo-film-phase-b-test-2026');
    await page.fill('#crud-year', '2026');
    await page.fill('#crud-score', '9.4');
    await page.fill('#crud-stream', 'https://example.com/phase-b/master.m3u8');
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 8000 });
    await page.waitForTimeout(450);

    await page.fill('#admin-movie-search', 'bo-film-phase-b-test-2026');
    await page.waitForTimeout(500);
    const createdVisible = (await page.textContent('table tbody tr'))?.includes('Phim Kiểm Thử Phase B');

    // Edit
    await page.locator('table tbody tr').first().locator('button:has-text("Sửa")').click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.waitForTimeout(300);
    await page.fill('#crud-title-vi', 'Phim Kiểm Thử Phase B Updated');
    await page.fill('#crud-year', '2025');
    await page.fill('#crud-stream', 'https://example.com/phase-b/updated.m3u8');
    await page.click('dialog[open] button[type="submit"]');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 8000 });
    await page.waitForTimeout(450);
    const updatedVisible = (await page.textContent('table tbody tr'))?.includes('Phim Kiểm Thử Phase B Updated');

    // Delete (Cancel -> Confirm)
    await page.locator('table tbody tr').first().locator('button[aria-label^="Xóa phim "]').click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Hủy bỏ")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 5000 });
    const keptOnCancel = (await page.locator('table tbody tr').count()) === 1;

    await page.locator('table tbody tr').first().locator('button[aria-label^="Xóa phim "]').click();
    await page.waitForSelector('dialog[open]', { timeout: 5000 });
    await page.click('dialog[open] button:has-text("Xóa vĩnh viễn")');
    await page.waitForFunction(() => !document.querySelector('dialog[open]'), { timeout: 8000 });
    await page.waitForTimeout(450);
    const removedOnConfirm = await page.isVisible('text=Không tìm thấy phim phù hợp');
    await page.click('button[aria-label="Xóa từ khóa tìm kiếm"]');
    await page.waitForTimeout(450);

    // 3d. Task Terminal ADM-04 Log-Level Filter Controls + Export .jsonl
    const terminalSection = page.locator('section[aria-labelledby="admin-terminal-heading"]');
    const filterGroup = terminalSection.locator('div[aria-label="Lọc nhật ký theo mức độ"]');
    const filterButtonsInfo = await filterGroup.locator('button').evaluateAll((btns) =>
      btns.map((b) => {
        const r = b.getBoundingClientRect();
        return {
          label: b.innerText.trim(),
          w: Math.round(r.width),
          h: Math.round(r.height),
          ariaPressed: b.getAttribute('aria-pressed'),
        };
      })
    );
    const totalLogLinesAll = await terminalSection.locator('[role="log"] > div.mb-1\\.5').count();
    await filterGroup.locator('button:has-text("Error")').click();
    await page.waitForTimeout(200);
    const errorFilterPressed = await filterGroup.locator('button:has-text("Error")').getAttribute('aria-pressed');
    const errorLogLines = await terminalSection.locator('[role="log"] > div.mb-1\\.5').allInnerTexts();
    const errorFilterOnlyErrors = errorLogLines.every((t) => t.toLowerCase().includes('[error]'));
    await filterGroup.locator('button:has-text("Success")').click();
    await page.waitForTimeout(200);
    const successLogLines = await terminalSection.locator('[role="log"] > div.mb-1\\.5').allInnerTexts();
    const successFilterOnlySuccess = successLogLines.every((t) => t.toLowerCase().includes('[success]'));
    await filterGroup.locator('button:has-text("Tất cả")').click();
    await page.waitForTimeout(200);

    const dlPromise = page.waitForEvent('download', { timeout: 8000 });
    await terminalSection.locator('button:has-text("Xuất tất cả")').click();
    const download = await dlPromise;
    const exportPath = path.join(ARTIFACT_DIR, 'exported_v2_admin_logs_phase_b.jsonl');
    await download.saveAs(exportPath);
    const exportedLines = fs.readFileSync(exportPath, 'utf8').trim().split('\n').filter(Boolean);
    const exportedValidJsonl =
      exportedLines.length > 0 &&
      exportedLines.every((l) => {
        try {
          const o = JSON.parse(l);
          return typeof o.id === 'number' && typeof o.level === 'string';
        } catch {
          return false;
        }
      });

    await terminalSection.scrollIntoViewIfNeeded();
    await page.waitForTimeout(250);
    const sTerm = await saveScreenshot(page, 'phase_b_04_terminal_filters_desktop_1440x900.png', false);
    results.screenshots.push({ name: 'terminal_filters', ...sTerm, caption: 'Phase B terminal log level filters desktop' });

    results.admFixVerifications.adm04TerminalLogFilters = {
      filterButtonsInfo,
      allButtonsGe44: filterButtonsInfo.length === 5 && filterButtonsInfo.every((b) => b.w >= 44 && b.h >= 44),
      totalLogLinesAll,
      errorFilterPressed,
      errorLogLineCount: errorLogLines.length,
      errorFilterOnlyErrors,
      successLogLineCount: successLogLines.length,
      successFilterOnlySuccess,
      pass:
        filterButtonsInfo.length === 5 &&
        filterButtonsInfo.every((b) => b.w >= 44 && b.h >= 44) &&
        errorFilterPressed === 'true' &&
        errorFilterOnlyErrors &&
        successFilterOnlySuccess,
    };

    results.admFixVerifications.adm05DialogTabTrap = {
      confirmTabLoop,
      confirmShiftTabLoop,
      crudTabLoop,
      crudShiftTabLoop,
      pass:
        confirmTabLoop.every(Boolean) &&
        confirmShiftTabLoop.every(Boolean) &&
        crudTabLoop.every(Boolean) &&
        crudShiftTabLoop.every(Boolean),
    };

    results.checks.operations = {
      seededCachedBadge: Boolean(seededRowText?.includes('Có mục playlist cache')),
      desktopErrorToast,
      perMovieClearSuccess: Boolean(badgeAfterClear?.includes('Chưa có cache')) && arsenalDeleted,
      globalClearRemainingDirs: remainingCacheDirs,
      invalidMode400: invalidMode.status === 400,
      latestTrigger200: latestResp.status === 200,
      disabledWhileRunning,
      sortResults,
      paginationBackPersisted: backUrl.includes('page=2') && backPage2Active === 'page',
      crudSlugErr: slugErr,
      crudCreateEditDeletePass: Boolean(createdVisible && updatedVisible && keptOnCancel && removedOnConfirm),
      exportedLineCount: exportedLines.length,
      exportedValidJsonl,
    };

    // =========================================================================
    // 4. RESPONSIVE, A11Y, TASTE SKILL 2.5 & ADM-01 MOBILE TOAST VERIFICATION
    // =========================================================================
    await page.evaluate(() => window.scrollTo(0, 0));
    await page.waitForTimeout(250);
    results.responsiveAudits.dashboardDesktop = await runVisualAndA11yAudit(page, 'dashboard_desktop_1440x900');

    // Tablet 768x1024
    await page.setViewportSize({ width: 768, height: 1024 });
    await page.waitForTimeout(350);
    results.responsiveAudits.dashboardTablet = await runVisualAndA11yAudit(page, 'dashboard_tablet_768x1024');
    const sTab = await saveScreenshot(page, 'phase_b_05_dashboard_tablet_768x1024.png', false);
    results.screenshots.push({ name: 'dashboard_tablet', ...sTab, caption: 'Phase B admin dashboard tablet 768x1024' });

    // Mobile 390x844 + ADM-01 LIVE TOAST OVERLAP CHECK!
    await page.setViewportSize({ width: 390, height: 844 });
    await page.waitForTimeout(350);
    await page.evaluate(() => window.scrollTo(0, 0));
    await page.click('button:has-text("Làm Mới Số Liệu")');
    await page.waitForSelector('div[role="status"].fixed', { timeout: 5000 });
    await page.waitForTimeout(200);

    const mobileToastPlacement = await page.evaluate(() => {
      const toast = document.querySelector('div[role="status"].fixed, div[role="alert"].fixed');
      const header = document.querySelector('header');
      if (!toast || !header) return { found: false };
      const tr = toast.getBoundingClientRect();
      const hr = header.getBoundingClientRect();
      return {
        found: true,
        toastTop: Math.round(tr.top),
        toastBottom: Math.round(tr.bottom),
        headerHeight: Math.round(hr.height),
        headerBottom: Math.round(hr.bottom),
        clearancePx: Math.round(tr.top - hr.bottom),
        belowHeaderNoOverlap: tr.top >= hr.bottom,
        toastClass: toast.className,
      };
    });
    results.admFixVerifications.adm01MobileToastBelowHeader = {
      ...mobileToastPlacement,
      pass: Boolean(mobileToastPlacement.found && mobileToastPlacement.belowHeaderNoOverlap),
    };

    const sMob = await saveScreenshot(page, 'phase_b_06_dashboard_mobile_390x844.png', false);
    results.screenshots.push({ name: 'dashboard_mobile', ...sMob, caption: 'Phase B mobile 390x844 toast cleanly below header' });

    results.responsiveAudits.dashboardMobile = await runVisualAndA11yAudit(page, 'dashboard_mobile_390x844');

    // Scroll to stacked movie cards on mobile
    await page.locator('#admin-movies-heading').scrollIntoViewIfNeeded();
    await page.waitForTimeout(250);
    const sMobCards = await saveScreenshot(page, 'phase_b_07_mobile_cards_390x844.png', false);
    results.screenshots.push({ name: 'mobile_cards', ...sMobCards, caption: 'Phase B mobile 390x844 stacked movie cards' });

    // ADM-07 backticks verification across dashboard + modal
    results.admFixVerifications.adm07NoRawBackticks = {
      dashboardDesktopBackticks: results.responsiveAudits.dashboardDesktop.backtickCount,
      modalBackticks,
      pass: results.responsiveAudits.dashboardDesktop.backtickCount === 0 && modalBackticks === 0,
    };

    // =========================================================================
    // 5. LOGOUT (0 post-logout 401s) + 5x BRUTE-FORCE 429 RATE LIMIT
    // =========================================================================
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.evaluate(() => window.scrollTo(0, 0));
    tracking401AfterLogout = true;
    await page.click('button:has-text("Đăng xuất")');
    await page.waitForSelector('#admin-password', { timeout: 8000 });
    await page.waitForTimeout(2800);
    tracking401AfterLogout = false;

    const bruteStatuses = [];
    for (let i = 1; i <= 6; i++) {
      await page.fill('#admin-password', `BrutePhaseB_${i}!`);
      const respP = page.waitForResponse((r) => r.url().includes('/api/admin/login'));
      await page.click('button[type="submit"]');
      const resp = await respP;
      bruteStatuses.push({
        attempt: i,
        status: resp.status(),
        retryAfter: resp.headers()['retry-after'] || null,
      });
      await page.waitForTimeout(120);
    }
    const lockoutText = (await page.textContent('#admin-auth-error'))?.trim();
    const s429 = await saveScreenshot(page, 'phase_b_08_rate_limit_429_desktop.png', false);
    results.screenshots.push({ name: 'rate_limit_429', ...s429, caption: 'Phase B brute force 429 lockout alert' });

    results.checks.logoutAndRateLimit = {
      postLogout401Count: postLogout401s.length,
      bruteStatuses,
      hit429: bruteStatuses.some((b) => b.status === 429),
      lockoutText,
    };
  } finally {
    if (browser) await browser.close().catch(() => {});
    if (backendProc && !backendProc.killed) {
      backendProc.kill('SIGTERM');
      await new Promise((r) => setTimeout(r, 350));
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

    const outJson = path.join(ARTIFACT_DIR, 'phase_b_telemetry.json');
    fs.writeFileSync(outJson, JSON.stringify(results, null, 2), 'utf8');
    console.log(
      JSON.stringify(
        {
          ok: true,
          outJson,
          gitHead: results.gitHead,
          dbIntact: results.dbIntegrity.intact,
          pageErrors: results.pageErrors.length,
          admFixVerifications: results.admFixVerifications,
          screenshots: results.screenshots.length,
        },
        null,
        2
      )
    );
  }
}

main().catch((err) => {
  console.error('PHASE_B_FATAL:', err);
  process.exit(1);
});
