import type HlsType from 'hls.js';
import { prefetchMovieDetail } from '../api';

let detailChunkPromise: Promise<unknown> | null = null;
let watchChunkPromise: Promise<unknown> | null = null;
let hlsClassPromise: Promise<typeof HlsType> | null = null;

export function loadHlsClass(): Promise<typeof HlsType> {
  if (!hlsClassPromise) {
    hlsClassPromise = import('hls.js')
      .then((mod) => mod.default)
      .catch((err) => {
        hlsClassPromise = null;
        throw err;
      });
  }
  return hlsClassPromise;
}

export function prefetchMovieDetailChunk(): void {
  if (!detailChunkPromise) {
    detailChunkPromise = import('../components/MovieDetailPage').catch(() => {
      detailChunkPromise = null;
    });
  }
}

export function prefetchWatchChunk(): void {
  if (!watchChunkPromise) {
    watchChunkPromise = import('../components/WatchPage').catch(() => {
      watchChunkPromise = null;
    });
  }
}

export function prefetchWatchBundle(): void {
  prefetchWatchChunk();
  void loadHlsClass().catch(() => {});
}

export function prefetchMovieIntent(
  slug: string,
  target: 'detail' | 'watch' = 'detail'
): void {
  if (!slug) return;
  prefetchMovieDetail(slug);
  if (target === 'watch') {
    prefetchWatchBundle();
  } else {
    prefetchMovieDetailChunk();
  }
}
