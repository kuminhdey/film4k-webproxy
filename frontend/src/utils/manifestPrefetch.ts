// Lightweight in-memory M3U8 manifest prefetch cache (zero hls.js import so MovieDetailPage stays tiny)
export interface ManifestCacheEntry {
  text: string;
  url: string;
  fetchedAt: number;
  startedAt: number;
}

interface EarlyManifestWindow {
  __BOFILM_EARLY_MANIFEST__?: {
    url: string;
    startedAt: number;
    promise: Promise<{ text: string; url: string } | null>;
  };
}

const MANIFEST_TTL_MS = 45_000;
const MAX_MANIFEST_CACHE = 12;
const manifestCache = new Map<string, ManifestCacheEntry>();
const inFlightManifests = new Map<string, Promise<ManifestCacheEntry | null>>();

export function normalizeManifestKey(rawUrl: string): string {
  if (!rawUrl || typeof window === 'undefined') return rawUrl;
  try {
    const parsed = new URL(rawUrl, window.location.origin);
    if (parsed.origin === window.location.origin) {
      return `${parsed.pathname}${parsed.search}`;
    }
    return parsed.toString();
  } catch {
    return rawUrl;
  }
}

function setManifestCache(key: string, entry: ManifestCacheEntry): void {
  if (manifestCache.has(key)) {
    manifestCache.delete(key);
  } else if (manifestCache.size >= MAX_MANIFEST_CACHE) {
    const oldest = manifestCache.keys().next().value;
    if (oldest !== undefined) {
      manifestCache.delete(oldest);
    }
  }
  manifestCache.set(key, entry);
}

function adoptEarlyBootstrapManifest(key: string): Promise<ManifestCacheEntry | null> | null {
  if (typeof window === 'undefined') return null;
  const win = window as unknown as EarlyManifestWindow;
  const early = win.__BOFILM_EARLY_MANIFEST__;
  if (!early || normalizeManifestKey(early.url) !== key) return null;

  delete win.__BOFILM_EARLY_MANIFEST__;
  const startedAt = early.startedAt || (typeof performance !== 'undefined' ? performance.now() : 0);
  const adopted = early.promise
    .then((res) => {
      if (!res || !res.text || !res.text.trimStart().startsWith('#EXTM3U')) return null;
      const entry: ManifestCacheEntry = {
        text: res.text,
        url: res.url || key,
        fetchedAt: Date.now(),
        startedAt,
      };
      setManifestCache(key, entry);
      return entry;
    })
    .catch(() => null)
    .finally(() => {
      inFlightManifests.delete(key);
    });

  inFlightManifests.set(key, adopted);
  return adopted;
}

export function prefetchManifest(url?: string | null): Promise<ManifestCacheEntry | null> {
  if (!url || typeof window === 'undefined') return Promise.resolve(null);
  const key = normalizeManifestKey(url);
  if (!key.includes('/api/stream/') && !key.includes('.m3u8')) {
    return Promise.resolve(null);
  }

  const cached = manifestCache.get(key);
  if (cached && Date.now() - cached.fetchedAt < MANIFEST_TTL_MS) {
    return Promise.resolve(cached);
  }

  const existing = inFlightManifests.get(key);
  if (existing) return existing;

  const earlyAdopted = adoptEarlyBootstrapManifest(key);
  if (earlyAdopted) return earlyAdopted;

  const startedAt = typeof performance !== 'undefined' ? performance.now() : 0;
  const req = fetch(url, { credentials: 'same-origin' })
    .then(async (res) => {
      if (!res.ok) return null;
      const text = await res.text();
      if (!text || !text.trimStart().startsWith('#EXTM3U')) return null;
      const entry: ManifestCacheEntry = {
        text,
        url: res.url || url,
        fetchedAt: Date.now(),
        startedAt,
      };
      setManifestCache(key, entry);
      return entry;
    })
    .catch(() => null)
    .finally(() => {
      inFlightManifests.delete(key);
    });

  inFlightManifests.set(key, req);
  return req;
}

export function consumePrefetchedManifest(url: string): ManifestCacheEntry | null {
  const key = normalizeManifestKey(url);
  const cached = manifestCache.get(key);
  if (!cached) return null;
  manifestCache.delete(key);
  if (Date.now() - cached.fetchedAt >= MANIFEST_TTL_MS) {
    return null;
  }
  return cached;
}

export function getInFlightManifest(url: string): Promise<ManifestCacheEntry | null> | undefined {
  const key = normalizeManifestKey(url);
  const existing = inFlightManifests.get(key);
  if (existing) return existing;
  return adoptEarlyBootstrapManifest(key) ?? undefined;
}

export function clearManifestCache(url?: string): void {
  if (!url) {
    manifestCache.clear();
    return;
  }
  manifestCache.delete(normalizeManifestKey(url));
}
