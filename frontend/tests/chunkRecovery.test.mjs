import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

function loadChunkRecovery() {
  const sourcePath = new URL('../src/utils/chunkRecovery.ts', import.meta.url);
  const source = readFileSync(sourcePath, 'utf8');
  const transpiled = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;

  const mod = { exports: {} };
  const require = createRequire(import.meta.url);
  const fn = new Function('require', 'module', 'exports', transpiled);
  fn(require, mod, mod.exports);
  return mod.exports;
}

const {
  CHUNK_RELOAD_KEY,
  CHUNK_RELOAD_COOLDOWN_MS,
  isChunkLoadError,
  recoverFromStaleChunk,
} = loadChunkRecovery();

function createMemoryStorage() {
  const map = new Map();
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => {
      map.set(k, String(v));
    },
    removeItem: (k) => {
      map.delete(k);
    },
  };
}

test('isChunkLoadError detects dynamic import and chunk load errors across browsers', () => {
  assert.equal(
    isChunkLoadError(
      new TypeError(
        'Failed to fetch dynamically imported module: https://secret.dangducminh.io.vn/assets/MovieDetailPage-WQHcQ6mW.js'
      )
    ),
    true
  );
  assert.equal(
    isChunkLoadError(new TypeError('Importing a module script failed.')),
    true
  );
  assert.equal(
    isChunkLoadError('error loading dynamically imported module'),
    true
  );
  assert.equal(isChunkLoadError(new Error('Loading chunk 42 failed.')), true);
  assert.equal(isChunkLoadError(new Error('Loading CSS chunk 7 failed.')), true);
  assert.equal(isChunkLoadError(new Error('Unable to preload CSS for /assets/x.css')), true);

  assert.equal(isChunkLoadError(new Error('Network timeout')), false);
  assert.equal(
    isChunkLoadError(new TypeError('Cannot read properties of undefined')),
    false
  );
  assert.equal(isChunkLoadError(null), false);
});

test('recoverFromStaleChunk reloads once, respects cooldown window, and allows retry after cooldown', async () => {
  const storage = createMemoryStorage();
  let reloads = 0;
  let purges = 0;

  const opts = (now) => ({
    now,
    storage,
    purgeCaches: async () => {
      purges += 1;
    },
    reload: () => {
      reloads += 1;
    },
  });

  const t0 = 1_700_000_000_000;
  assert.equal(recoverFromStaleChunk(opts(t0)), true);
  assert.equal(storage.getItem(CHUNK_RELOAD_KEY), String(t0));

  // Second call inside cooldown must not reload again
  assert.equal(recoverFromStaleChunk(opts(t0 + 2_000)), false);

  // Wait for Promise.race microtask/finally to fire reload
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(purges, 1);
  assert.equal(reloads, 1);

  // After cooldown expires, recovery reloads again
  assert.equal(
    recoverFromStaleChunk(opts(t0 + CHUNK_RELOAD_COOLDOWN_MS + 1)),
    true
  );
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(purges, 2);
  assert.equal(reloads, 2);
});
