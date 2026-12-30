import React, { type ComponentType, type LazyExoticComponent } from 'react';

export const CHUNK_RELOAD_KEY = 'bofilm_chunk_reload_ts';
export const CHUNK_RELOAD_COOLDOWN_MS = 15_000;

const CHUNK_ERROR_PATTERNS = [
  'failed to fetch dynamically imported module',
  'dynamically imported module',
  'importing a module script failed',
  'error loading dynamically imported module',
  'loading chunk',
  'loading css chunk',
  'unable to preload css',
];

export function isChunkLoadError(error: unknown): boolean {
  const message =
    error instanceof Error
      ? error.message
      : typeof error === 'string'
        ? error
        : String(error ?? '');
  const lower = message.toLowerCase();
  return CHUNK_ERROR_PATTERNS.some((pattern) => lower.includes(pattern));
}

export interface RecoverOptions {
  now?: number;
  storage?: Pick<Storage, 'getItem' | 'setItem'> | null;
  reload?: () => void;
  purgeCaches?: () => Promise<void>;
}

async function defaultPurgeCaches(): Promise<void> {
  if (typeof window === 'undefined' || !('caches' in window)) return;
  try {
    const keys = await window.caches.keys();
    await Promise.all(keys.map((key) => window.caches.delete(key)));
  } catch {
    // Ignore storage/cache cleanup errors
  }
}

export function recoverFromStaleChunk(options: RecoverOptions = {}): boolean {
  const now = options.now ?? Date.now();
  const storage =
    options.storage !== undefined
      ? options.storage
      : typeof window !== 'undefined'
        ? (() => {
            try {
              return window.sessionStorage;
            } catch {
              return null;
            }
          })()
        : null;
  const reload =
    options.reload ??
    (typeof window !== 'undefined'
      ? () => window.location.reload()
      : () => {});

  if (storage) {
    try {
      const raw = storage.getItem(CHUNK_RELOAD_KEY);
      const lastTs = raw ? Number(raw) : 0;
      if (Number.isFinite(lastTs) && lastTs > 0 && now - lastTs < CHUNK_RELOAD_COOLDOWN_MS) {
        return false;
      }
      storage.setItem(CHUNK_RELOAD_KEY, String(now));
    } catch {
      // Proceed even if sessionStorage is restricted
    }
  }

  const purge = options.purgeCaches ?? defaultPurgeCaches;
  const timeout = new Promise<void>((resolve) => {
    setTimeout(resolve, 400);
  });

  Promise.race([
    Promise.resolve()
      .then(() => purge())
      .catch(() => {}),
    timeout,
  ]).finally(() => {
    reload();
  });

  return true;
}

export function lazyWithRetry<T extends ComponentType<any>>(
  importer: () => Promise<{ default: T }>
): LazyExoticComponent<T> {
  return React.lazy(() =>
    importer().catch((err: unknown) => {
      if (isChunkLoadError(err) && recoverFromStaleChunk()) {
        return new Promise<{ default: T }>(() => {});
      }
      throw err;
    })
  );
}
