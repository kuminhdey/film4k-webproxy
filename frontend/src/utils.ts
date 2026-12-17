import { HistoryItem } from './types';

const HISTORY_KEY = 'bofilm_history';
const FAVORITES_KEY = 'bofilm_favorites';
const RESUME_KEY_PREFIX = 'bofilm_resume_';

const LEGACY_PROXY_HOSTS = new Set([
  'secret.dangducminh.io.vn',
  'secret1.dangducminh.io.vn',
]);

export type TmdbWidthToken = 'w185' | 'w300' | 'w342' | 'w500' | 'w780' | 'w1280' | 'original';

export type ImageVariant =
  | TmdbWidthToken
  | 'thumb'
  | 'card'
  | 'wide'
  | 'poster'
  | 'blur'
  | 'backdrop'
  | 'hero';

// ===== Centralized Reactive Favorites Store (`FE-04`: zero per-card JSON.parse or window listeners) =====
let favoritesCache: string[] | null = null;
let favoritesSetCache: Set<string> | null = null;
const favoritesListeners = new Set<() => void>();
let favoritesStorageBound = false;

function readFavoritesFromStorage(): string[] {
  if (typeof window === 'undefined') return [];
  try {
    const data = localStorage.getItem(FAVORITES_KEY);
    if (!data) return [];
    const parsed: unknown = JSON.parse(data);
    return Array.isArray(parsed)
      ? parsed.filter((item): item is string => typeof item === 'string')
      : [];
  } catch {
    return [];
  }
}

function ensureFavoritesCache(): { list: string[]; set: Set<string> } {
  if (favoritesCache === null || favoritesSetCache === null) {
    favoritesCache = readFavoritesFromStorage();
    favoritesSetCache = new Set(favoritesCache);
  }
  return { list: favoritesCache, set: favoritesSetCache };
}

function notifyFavoritesListeners(): void {
  for (const listener of favoritesListeners) {
    listener();
  }
}

function refreshFavoritesFromStorage(): void {
  favoritesCache = readFavoritesFromStorage();
  favoritesSetCache = new Set(favoritesCache);
  notifyFavoritesListeners();
}

function bindFavoritesGlobalListeners(): void {
  if (favoritesStorageBound || typeof window === 'undefined') return;
  favoritesStorageBound = true;
  window.addEventListener('storage', (e) => {
    if (!e.key || e.key === FAVORITES_KEY) {
      refreshFavoritesFromStorage();
    }
  });
}

export function subscribeFavorites(listener: () => void): () => void {
  bindFavoritesGlobalListeners();
  favoritesListeners.add(listener);
  return () => {
    favoritesListeners.delete(listener);
  };
}

export function getFavoritesSnapshot(): ReadonlySet<string> {
  return ensureFavoritesCache().set;
}

export function saveHistory(item: {
  slug: string;
  name: string;
  episodeName?: string;
  episodeSlug?: string;
  posterUrl: string;
  time?: number;
  duration?: number;
}) {
  if (typeof window === 'undefined') return;
  try {
    const list = getHistory();
    const existing = list.find((i) => i.slug === item.slug);
    const filtered = list.filter((i) => i.slug !== item.slug);
    filtered.unshift({
      ...item,
      time: item.time ?? existing?.time,
      duration: item.duration ?? existing?.duration,
      timestamp: Date.now(),
    });
    localStorage.setItem(HISTORY_KEY, JSON.stringify(filtered.slice(0, 50)));
    window.dispatchEvent(new Event('bofilm_history_update'));
  } catch (e) {
    console.error('Failed to save history', e);
  }
}

export function getHistory(): HistoryItem[] {
  if (typeof window === 'undefined') return [];
  try {
    const data = localStorage.getItem(HISTORY_KEY);
    return data ? JSON.parse(data) : [];
  } catch {
    return [];
  }
}

export function getContinueWatching(): HistoryItem[] {
  if (typeof window === 'undefined') return [];
  try {
    const history = getHistory();
    const result: HistoryItem[] = [];

    for (const item of history) {
      let time = item.time;
      let duration = item.duration;
      let episodeSlug = item.episodeSlug;
      let episodeName = item.episodeName;

      // 1. Check direct playback position lookup
      let pos =
        getPlaybackPosition(item.slug, episodeSlug || 'default') ||
        getPlaybackPosition(item.slug, 'default');

      // 2. Scan resume keys if not found directly
      if (!pos) {
        let latestTimestamp = 0;
        const prefix = `${RESUME_KEY_PREFIX}${item.slug}_`;
        for (let i = 0; i < localStorage.length; i++) {
          const key = localStorage.key(i);
          if (key && key.startsWith(prefix)) {
            try {
              const val = JSON.parse(localStorage.getItem(key) || '{}');
              if (
                val &&
                typeof val.time === 'number' &&
                val.time > 5 &&
                val.updatedAt &&
                val.updatedAt > latestTimestamp
              ) {
                latestTimestamp = val.updatedAt;
                pos = val;
                const epPart = key.slice(prefix.length);
                if (epPart && epPart !== 'default') {
                  episodeSlug = epPart;
                  if (!episodeName) {
                    const clean = epPart.replace(/^tap-/i, '');
                    episodeName = `Tập ${clean}`;
                  }
                }
              }
            } catch {
              // ignore malformed resume entry
            }
          }
        }
      }

      if (pos) {
        time = pos.time;
        duration = pos.duration;
      }

      if (
        time !== undefined &&
        duration !== undefined &&
        time > 5 &&
        duration > 0 &&
        time < duration - 15 &&
        time / duration < 0.96
      ) {
        result.push({
          ...item,
          time,
          duration,
          episodeSlug,
          episodeName,
        });
      }
    }

    return result;
  } catch {
    return [];
  }
}

export function removeHistoryItem(slug: string) {
  if (typeof window === 'undefined') return;
  try {
    const list = getHistory().filter((i) => i.slug !== slug);
    localStorage.setItem(HISTORY_KEY, JSON.stringify(list));
    clearPlaybackPosition(slug);
    window.dispatchEvent(new Event('bofilm_history_update'));
  } catch (e) {
    console.error('Failed to remove history item', e);
  }
}

export function clearHistory() {
  if (typeof window === 'undefined') return;
  try {
    localStorage.removeItem(HISTORY_KEY);
    clearAllPlaybackPositions();
    window.dispatchEvent(new Event('bofilm_history_update'));
  } catch (e) {
    console.error('Failed to clear history', e);
  }
}

export function getFavorites(): string[] {
  return [...ensureFavoritesCache().list];
}

export function isFavorite(slug: string): boolean {
  return ensureFavoritesCache().set.has(slug);
}

export function toggleFavorite(slug: string): boolean {
  if (typeof window === 'undefined') return false;
  try {
    const { list, set } = ensureFavoritesCache();
    let updated: string[];
    let isAdded = false;
    if (set.has(slug)) {
      updated = list.filter((s) => s !== slug);
    } else {
      updated = [slug, ...list];
      isAdded = true;
    }
    favoritesCache = updated;
    favoritesSetCache = new Set(updated);
    localStorage.setItem(FAVORITES_KEY, JSON.stringify(updated));
    notifyFavoritesListeners();
    window.dispatchEvent(new Event('bofilm_favorites_update'));
    return isAdded;
  } catch (e) {
    console.error('Failed to toggle favorite', e);
    return false;
  }
}

export function cn(...classes: (string | undefined | null | false)[]) {
  return classes.filter(Boolean).join(' ');
}

const TMDB_SIZE_PATH_RE = /^\/t\/p\/(original|w\d+)\//i;

function resolveTmdbWidthToken(variant: ImageVariant): string | null {
  switch (variant) {
    case 'w185':
    case 'thumb':
      return 'w185';
    case 'w300':
    case 'blur':
      return 'w300';
    case 'w342':
    case 'card':
      return 'w342';
    case 'w500':
    case 'wide':
    case 'poster':
      return 'w500';
    case 'w780':
    case 'backdrop':
      return 'w780';
    case 'w1280':
      return 'w1280';
    case 'hero':
      return typeof window !== 'undefined' && window.innerWidth < 768 ? 'w780' : 'w1280';
    case 'original':
      return null;
  }
}

function optimizeTmdbUrl(parsed: URL, variant: ImageVariant): string {
  const token = resolveTmdbWidthToken(variant);
  if (!token || !TMDB_SIZE_PATH_RE.test(parsed.pathname)) {
    return parsed.toString();
  }
  const optimized = new URL(parsed.toString());
  optimized.pathname = optimized.pathname.replace(TMDB_SIZE_PATH_RE, `/t/p/${token}/`);
  return optimized.toString();
}

function parseNormalizedExternalImageUrl(url?: string | null): URL | null {
  if (!url || typeof url !== 'string') return null;
  let trimmed = url.trim();
  if (!trimmed) return null;

  if (trimmed.startsWith('/api/proxy/image') || trimmed.startsWith('/proxy/image')) {
    try {
      const origin =
        typeof window !== 'undefined' ? window.location.origin : 'http://localhost';
      const wrapper = new URL(trimmed, origin);
      const inner = wrapper.searchParams.get('url');
      if (!inner) return null;
      trimmed = inner.trim();
    } catch {
      return null;
    }
  }

  if (trimmed.startsWith('//')) {
    trimmed = `https:${trimmed}`;
  }

  try {
    let parsed = new URL(trimmed);
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
      return null;
    }
    let guard = 0;
    while (LEGACY_PROXY_HOSTS.has(parsed.hostname.toLowerCase()) && guard < 3) {
      guard += 1;
      const innerUrl = parsed.searchParams.get('url');
      if (innerUrl) {
        parsed = new URL(innerUrl);
        if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
          return null;
        }
      } else {
        break;
      }
    }
    return parsed;
  } catch {
    return null;
  }
}

/**
 * Generates a responsive `srcSet` string for TMDB CDN image URLs (returns `undefined` for non-TMDB URLs).
 */
export function getTmdbSrcSet(
  url?: string | null,
  widths: (number | TmdbWidthToken)[] = ['w780', 'w1280']
): string | undefined {
  const parsed = parseNormalizedExternalImageUrl(url);
  if (!parsed) return undefined;
  const host = parsed.hostname.toLowerCase();
  if (
    (host !== 'image.tmdb.org' && !host.endsWith('.tmdb.org')) ||
    !TMDB_SIZE_PATH_RE.test(parsed.pathname)
  ) {
    return undefined;
  }

  const entries: string[] = [];
  for (const w of widths) {
    const num =
      typeof w === 'number'
        ? w
        : parseInt(w.replace(/^w/i, ''), 10);
    if (!Number.isFinite(num) || num <= 0) continue;
    const candidate = new URL(parsed.toString());
    candidate.pathname = candidate.pathname.replace(TMDB_SIZE_PATH_RE, `/t/p/w${num}/`);
    entries.push(`${candidate.toString()} ${num}w`);
  }

  return entries.length > 0 ? entries.join(', ') : undefined;
}

/**
 * Validates and normalizes image URLs using strict URL parsing (`new URL()`).
 * Rejects non-HTTP(S) external schemes (e.g., `javascript:`), unwraps dead legacy proxy hosts,
 * and optimizes TMDB image widths per display slot (`FE-04`) to cut payload bytes & improve LCP.
 */
export function getImageUrl(
  url?: string | null,
  variant: ImageVariant = 'poster'
): string {
  if (!url || typeof url !== 'string') {
    return '/logo.png';
  }

  let trimmed = url.trim();
  if (!trimmed) {
    return '/logo.png';
  }

  if (
    trimmed.startsWith('/api/proxy/image') ||
    trimmed.startsWith('/proxy/image') ||
    trimmed.startsWith('blob:')
  ) {
    return trimmed;
  }

  if (trimmed.startsWith('data:')) {
    return /^data:image\/[a-zA-Z0-9.+-]+;base64,/i.test(trimmed) ? trimmed : '/logo.png';
  }

  if (trimmed.startsWith('/') && !trimmed.startsWith('//')) {
    return trimmed === '/placeholder.png' ? '/logo-64.png' : trimmed;
  }

  if (trimmed.startsWith('//')) {
    trimmed = `https:${trimmed}`;
  }

  try {
    let parsed = new URL(trimmed);
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
      return '/logo.png';
    }

    // Unwrap legacy hardcoded proxy URLs (`https://secret.dangducminh.io.vn/?url=...`)
    let guard = 0;
    while (LEGACY_PROXY_HOSTS.has(parsed.hostname.toLowerCase()) && guard < 3) {
      guard += 1;
      const innerUrl = parsed.searchParams.get('url');
      if (innerUrl) {
        parsed = new URL(innerUrl);
        if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
          return '/logo.png';
        }
      } else if (parsed.pathname.startsWith('/api/proxy/image')) {
        return `${parsed.pathname}${parsed.search}`;
      } else {
        break;
      }
    }

    const host = parsed.hostname.toLowerCase();
    if (host === 'image.tmdb.org' || host.endsWith('.tmdb.org')) {
      return optimizeTmdbUrl(parsed, variant);
    }

    return `/api/proxy/image?url=${encodeURIComponent(parsed.toString())}`;
  } catch {
    return '/logo.png';
  }
}

/**
 * Validates external iframe embed URLs (`CRIT-03`).
 * Allows ONLY `https:`/`http:` URLs whose origin strictly differs from `window.location.origin`
 * so sandboxed iframes (`allow-scripts allow-same-origin`) can never escape or read parent storage.
 */
export function sanitizeEmbedUrl(raw?: string | null): string {
  if (!raw || typeof raw !== 'string') return '';
  let candidate = raw.trim();
  if (!candidate || candidate.includes('.m3u8')) return '';

  try {
    let parsed = new URL(candidate);
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
      return '';
    }

    if (LEGACY_PROXY_HOSTS.has(parsed.hostname.toLowerCase())) {
      const inner = parsed.searchParams.get('url');
      if (!inner) return '';
      parsed = new URL(inner);
      if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
        return '';
      }
    }

    if (parsed.pathname.toLowerCase().endsWith('.m3u8') || parsed.toString().includes('.m3u8')) {
      return '';
    }

    if (typeof window !== 'undefined' && parsed.origin === window.location.origin) {
      return '';
    }

    return parsed.toString();
  } catch {
    return '';
  }
}

export function savePlaybackPosition(
  movieSlug: string,
  episodeSlug: string,
  time: number,
  duration: number
) {
  if (typeof window === 'undefined' || !movieSlug) return;
  try {
    const key = `${RESUME_KEY_PREFIX}${movieSlug}_${episodeSlug || 'default'}`;
    if (time > 5 && duration > 0 && time < duration - 15) {
      localStorage.setItem(
        key,
        JSON.stringify({
          time: Math.floor(time),
          duration: Math.floor(duration),
          updatedAt: Date.now(),
        })
      );
    } else if (duration > 0 && time >= duration - 15) {
      localStorage.removeItem(key);
    }

    const list = getHistory();
    const itemIndex = list.findIndex((i) => i.slug === movieSlug);
    if (itemIndex >= 0) {
      list[itemIndex].time = Math.floor(time);
      list[itemIndex].duration = Math.floor(duration);
      if (episodeSlug) {
        list[itemIndex].episodeSlug = episodeSlug;
      }
      localStorage.setItem(HISTORY_KEY, JSON.stringify(list));
      window.dispatchEvent(new Event('bofilm_history_update'));
    }
  } catch (e) {
    console.error('Failed to save playback position', e);
  }
}

export function getPlaybackPosition(
  movieSlug: string,
  episodeSlug: string
): { time: number; duration: number; updatedAt: number } | null {
  if (typeof window === 'undefined' || !movieSlug) return null;
  try {
    const key = `${RESUME_KEY_PREFIX}${movieSlug}_${episodeSlug || 'default'}`;
    const raw = localStorage.getItem(key);
    if (!raw) return null;
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed.time === 'number' && parsed.time > 5) {
      return parsed;
    }
  } catch {
    return null;
  }
  return null;
}

export function clearPlaybackPosition(movieSlug: string, episodeSlug?: string) {
  if (typeof window === 'undefined' || !movieSlug) return;
  try {
    if (episodeSlug) {
      const key = `${RESUME_KEY_PREFIX}${movieSlug}_${episodeSlug}`;
      localStorage.removeItem(key);
    } else {
      const prefix = `${RESUME_KEY_PREFIX}${movieSlug}_`;
      const keysToRemove: string[] = [];
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        if (k && k.startsWith(prefix)) keysToRemove.push(k);
      }
      keysToRemove.forEach((k) => localStorage.removeItem(k));
    }
  } catch {
    // ignore storage errors
  }
}

export function clearAllPlaybackPositions() {
  if (typeof window === 'undefined') return;
  try {
    const keysToRemove: string[] = [];
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i);
      if (key && key.startsWith(RESUME_KEY_PREFIX)) keysToRemove.push(key);
    }
    keysToRemove.forEach((key) => localStorage.removeItem(key));
  } catch (e) {
    console.error('Failed to clear playback positions', e);
  }
}

export function formatTime(seconds: number): string {
  if (!seconds || isNaN(seconds) || seconds < 0) return '00:00';
  const totalSecs = Math.floor(seconds);
  const hrs = Math.floor(totalSecs / 3600);
  const mins = Math.floor((totalSecs % 3600) / 60);
  const secs = totalSecs % 60;
  const pad = (n: number) => n.toString().padStart(2, '0');

  if (hrs > 0) {
    return `${hrs}:${pad(mins)}:${pad(secs)}`;
  }
  return `${pad(mins)}:${pad(secs)}`;
}
