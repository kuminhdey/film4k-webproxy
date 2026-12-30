import type {
  FragmentLoaderConstructor,
  FragmentLoaderContext,
  HlsConfig,
  Loader,
  LoaderCallbacks,
  LoaderConfiguration,
  LoaderContext,
  LoaderResponse,
  LoaderStats,
  PlaylistLoaderConstructor,
  PlaylistLoaderContext,
} from 'hls.js';
import {
  clearManifestCache,
  consumePrefetchedManifest,
  getInFlightManifest,
  prefetchManifest,
} from './manifestPrefetch';

export { clearManifestCache, prefetchManifest };

// PNG signature: 0x89, 'P', 'N', 'G', '\r', '\n', 0x1A, '\n'
const PNG_SIG = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);

/**
 * Strip fake PNG header from obfuscated MPEG-TS / fMP4 video chunks.
 * Checks for PNG magic bytes, parses until IEND chunk, fMP4 box header, or finds
 * 3 consecutive MPEG-TS packet sync bytes (0x47 at i, i + 188, i + 376).
 */
export function stripPngHeader(buffer: ArrayBufferLike): ArrayBufferLike {
  if (!buffer || buffer.byteLength < PNG_SIG.length) {
    return buffer;
  }

  const bytes = new Uint8Array(buffer);
  let isPng = true;
  for (let i = 0; i < PNG_SIG.length; i++) {
    if (bytes[i] !== PNG_SIG[i]) {
      isPng = false;
      break;
    }
  }

  // Not a PNG obfuscated chunk - return original buffer
  if (!isPng) {
    return buffer;
  }

  // First method: Standard PNG chunk parser searching for Film4k APNG 'raWa' chunk or legacy 'IEND' trailer
  const dataView = new DataView(buffer);
  let offset = PNG_SIG.length;

  while (offset + 8 <= bytes.length) {
    const chunkLength = dataView.getUint32(offset, false);

    // Check for Film4k APNG custom 'raWa' chunk: 114, 97, 87, 97 ('r', 'a', 'W', 'a')
    if (
      bytes[offset + 4] === 114 &&
      bytes[offset + 5] === 97 &&
      bytes[offset + 6] === 87 &&
      bytes[offset + 7] === 97
    ) {
      const dataStart = offset + 8;
      if (dataStart + chunkLength <= bytes.length) {
        return buffer.slice(dataStart, dataStart + chunkLength);
      }
      return buffer;
    }

    if (offset + 12 > bytes.length) {
      break;
    }
    const chunkEnd = offset + 12 + chunkLength;
    if (chunkEnd > bytes.length) {
      break;
    }

    // Check for 'IEND' chunk: 73, 69, 78, 68 ('I', 'E', 'N', 'D')
    if (
      bytes[offset + 4] === 73 &&
      bytes[offset + 5] === 69 &&
      bytes[offset + 6] === 78 &&
      bytes[offset + 7] === 68
    ) {
      if (chunkEnd < bytes.length) {
        return buffer.slice(chunkEnd);
      }
    }
    offset = chunkEnd;
  }

  // Second method: Search for fMP4 box header (ftyp, styp, moof, moov) in first 512 bytes
  for (let i = PNG_SIG.length; i + 8 <= Math.min(bytes.length, 512); i++) {
    const t0 = bytes[i + 4];
    const t1 = bytes[i + 5];
    const t2 = bytes[i + 6];
    const t3 = bytes[i + 7];
    if (
      (t0 === 102 && t1 === 116 && t2 === 121 && t3 === 112) || // ftyp
      (t0 === 115 && t1 === 116 && t2 === 121 && t3 === 112) || // styp
      (t0 === 109 && t1 === 111 && t2 === 111 && t3 === 102) || // moof
      (t0 === 109 && t1 === 111 && t2 === 111 && t3 === 118) // moov
    ) {
      return buffer.slice(i);
    }
  }

  // Third method: Search for MPEG-TS sync byte 0x47 (71) verified across 3 packet boundaries
  // (i, i + 188, i + 376) to prevent false-positive slicing inside compressed PNG IDAT data.
  for (let i = PNG_SIG.length; i < bytes.length; i++) {
    if (bytes[i] === 0x47) {
      if (i + 376 < bytes.length) {
        if (bytes[i + 188] === 0x47 && bytes[i + 376] === 0x47) {
          return buffer.slice(i);
        }
      } else if (i + 188 < bytes.length) {
        if (bytes[i + 188] === 0x47) {
          return buffer.slice(i);
        }
      } else {
        return buffer.slice(i);
      }
    }
  }

  return buffer;
}

export function extractCleanBuffer(data: unknown): unknown {
  if (data instanceof ArrayBuffer) {
    return stripPngHeader(data);
  }
  if (ArrayBuffer.isView(data)) {
    const rawBuf = data.buffer.slice(
      data.byteOffset,
      data.byteOffset + data.byteLength
    );
    return stripPngHeader(rawBuf);
  }
  return data;
}

export type StatsCallback = (info: {
  mb: number;
  totalMb: number;
  sec: number;
  speedMbps: string;
  isCdn: boolean;
  type: string;
}) => void;

type BaseLoaderConstructor = new (config: HlsConfig) => Loader<LoaderContext>;
type FragCallbacks = LoaderCallbacks<FragmentLoaderContext>;
type FragNetworkDetails = Parameters<FragCallbacks['onSuccess']>[3];
type PlaylistCallbacks = LoaderCallbacks<PlaylistLoaderContext>;

export type Film4kLoaderClass = FragmentLoaderConstructor & {
  reset(): void;
  bytesLoaded(): number;
};

/**
 * Custom `hls.js` playlist loader (`pLoader`) that serves prefetched/in-flight `master.m3u8`
 * responses directly from `manifestPrefetch.ts` with zero duplicate network round-trips.
 */
export function createFilm4kPlaylistLoader(
  BaseLoader: BaseLoaderConstructor
): PlaylistLoaderConstructor {
  class Film4kPlaylistLoader extends BaseLoader {
    private abortedPrefetch = false;
    private prefetchTimer: ReturnType<typeof setTimeout> | null = null;

    constructor(config: HlsConfig) {
      super(config);
      const originalLoad = this.load.bind(this);
      const originalAbort = this.abort.bind(this);
      const originalDestroy = this.destroy.bind(this);

      const cancelPendingPrefetch = () => {
        this.abortedPrefetch = true;
        if (this.prefetchTimer !== null) {
          clearTimeout(this.prefetchTimer);
          this.prefetchTimer = null;
        }
      };

      this.abort = () => {
        cancelPendingPrefetch();
        originalAbort();
      };

      this.destroy = () => {
        cancelPendingPrefetch();
        originalDestroy();
      };

      this.load = (
        context: PlaylistLoaderContext,
        loaderConfig: LoaderConfiguration,
        callbacks: PlaylistCallbacks
      ) => {
        cancelPendingPrefetch();
        this.abortedPrefetch = false;
        const isManifest = context.type === 'manifest';

        if (!isManifest) {
          originalLoad(
            context,
            loaderConfig,
            callbacks as unknown as LoaderCallbacks<LoaderContext>
          );
          return;
        }

        const deliver = (text: string, resolvedUrl: string, startedAt: number) => {
          if (this.abortedPrefetch) return;
          const byteLen = text.length;
          const now = typeof performance !== 'undefined' ? performance.now() : 0;
          const stats: LoaderStats = {
            aborted: false,
            loaded: byteLen,
            retry: 0,
            total: byteLen,
            chunkCount: 1,
            bwEstimate: 0,
            loading: {
              start: startedAt || now,
              first: now,
              end: now,
            },
            parsing: {
              start: 0,
              end: 0,
            },
            buffering: {
              start: 0,
              first: 0,
              end: 0,
            },
          };
          this.context = context;
          this.stats = stats;
          callbacks.onSuccess(
            { url: resolvedUrl || context.url, data: text },
            stats,
            context,
            null
          );
        };

        const cached = consumePrefetchedManifest(context.url);
        if (cached) {
          this.context = context;
          // Always defer delivery asynchronously so hls.js registers the loader,
          // attaches media, and binds MANIFEST_PARSED before callbacks.onSuccess fires.
          this.prefetchTimer = setTimeout(() => {
            this.prefetchTimer = null;
            deliver(cached.text, cached.url, cached.startedAt);
          }, 0);
          return;
        }

        const inFlight = getInFlightManifest(context.url);
        if (inFlight) {
          this.context = context;
          void inFlight.then((entry) => {
            if (this.abortedPrefetch) return;
            if (entry) {
              clearManifestCache(context.url);
              this.prefetchTimer = setTimeout(() => {
                this.prefetchTimer = null;
                deliver(entry.text, entry.url, entry.startedAt);
              }, 0);
            } else {
              originalLoad(
                context,
                loaderConfig,
                callbacks as unknown as LoaderCallbacks<LoaderContext>
              );
            }
          });
          return;
        }

        originalLoad(
          context,
          loaderConfig,
          callbacks as unknown as LoaderCallbacks<LoaderContext>
        );
      };
    }
  }

  return Film4kPlaylistLoader as unknown as PlaylistLoaderConstructor;
}

export function createFilm4kFragmentLoader(
  BaseLoader: BaseLoaderConstructor,
  statsListener: StatsCallback | null = null
): Film4kLoaderClass {
  let cumulativeBytesLoaded = 0;

  class Film4kFragmentLoader extends BaseLoader {
    static reset(): void {
      cumulativeBytesLoaded = 0;
    }
    static bytesLoaded(): number {
      return cumulativeBytesLoaded;
    }

    constructor(config: HlsConfig) {
      super(config);
      const originalLoad = this.load.bind(this);

      this.load = function (
        context: FragmentLoaderContext,
        loaderConfig: LoaderConfiguration,
        callbacks: FragCallbacks
      ) {
        const isCdn = Boolean(
          context.url && (context.url.includes('cdn') || context.url.startsWith('http'))
        );
        const fragType = context.frag?.type || 'frag';
        const startTime = performance.now();

        const customCallbacks: FragCallbacks = {
          ...callbacks,
          onSuccess: function (
            response: LoaderResponse,
            stats: LoaderStats,
            ctx: FragmentLoaderContext,
            networkDetails: FragNetworkDetails
          ) {
            if (response && response.data) {
              response.data = extractCleanBuffer(response.data) as string | ArrayBuffer;
            }

            const chunkBytes =
              response && response.data instanceof ArrayBuffer
                ? response.data.byteLength
                : response && typeof response.data === 'string'
                ? response.data.length
                : 0;
            cumulativeBytesLoaded += chunkBytes;

            const mb = chunkBytes / (1024 * 1024);
            const totalMb = Number((cumulativeBytesLoaded / (1024 * 1024)).toFixed(1));

            const elapsedSec = Math.max(0.05, (performance.now() - startTime) / 1000);
            const rawSpeed = (chunkBytes * 8) / (elapsedSec * 1_000_000);
            const speedMbps = chunkBytes > 0 ? rawSpeed.toFixed(2) : '—';

            if (statsListener) {
              statsListener({
                mb,
                totalMb,
                sec: Number(elapsedSec.toFixed(2)),
                speedMbps,
                isCdn,
                type: fragType,
              });
            }

            callbacks.onSuccess(response, stats, ctx, networkDetails);
          },
          onError: function (
            err: { code: number; text: string },
            ctx: FragmentLoaderContext,
            networkDetails: FragNetworkDetails,
            stats: LoaderStats
          ) {
            console.warn('[Film4kFragmentLoader] Chunk download error:', err);
            callbacks.onError(err, ctx, networkDetails, stats);
          },
        };

        originalLoad(
          context,
          loaderConfig,
          customCallbacks as unknown as LoaderCallbacks<LoaderContext>
        );
      };
    }
  }

  return Film4kFragmentLoader as unknown as Film4kLoaderClass;
}
