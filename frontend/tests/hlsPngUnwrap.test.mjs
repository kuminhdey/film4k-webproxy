import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

const PNG_SIG = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);

function loadStripPngHeader() {
  const sourcePath = new URL('../src/utils/hlsLoader.ts', import.meta.url);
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
  fn(
    (id) => {
      if (id === './manifestPrefetch') {
        return {
          clearManifestCache() {},
          consumePrefetchedManifest() { return null; },
          getInFlightManifest() { return null; },
          prefetchManifest() {},
        };
      }
      return require(id);
    },
    mod,
    mod.exports
  );
  return mod.exports.stripPngHeader;
}

const stripPngHeader = loadStripPngHeader();

function makeChunk(type, payload) {
  const data = payload instanceof Uint8Array ? payload : new Uint8Array(payload);
  const out = new Uint8Array(12 + data.length);
  const view = new DataView(out.buffer);
  view.setUint32(0, data.length, false);
  for (let i = 0; i < 4; i++) {
    out[4 + i] = type.charCodeAt(i);
  }
  out.set(data, 8);
  // 4-byte placeholder CRC32
  out.set([0xde, 0xad, 0xbe, 0xef], 8 + data.length);
  return out;
}

function concatBytes(...arrays) {
  const total = arrays.reduce((sum, a) => sum + a.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const a of arrays) {
    out.set(a, offset);
    offset += a.length;
  }
  return out;
}

test('extracts exact fMP4 init segment from APNG raWa chunk without trailing CRC/IEND bytes', () => {
  const initPayload = new Uint8Array([
    0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x35,
    0x00, 0x00, 0x00, 0x10, 0x6d, 0x6f, 0x6f, 0x76, 0x01, 0x02, 0x03, 0x04,
  ]);

  const apng = concatBytes(
    PNG_SIG,
    makeChunk('IHDR', new Uint8Array(13)),
    makeChunk('acTL', new Uint8Array(8)),
    makeChunk('fcTL', new Uint8Array(26)),
    makeChunk('IDAT', new Uint8Array(16)),
    makeChunk('fcTL', new Uint8Array(26)),
    makeChunk('fdAT', new Uint8Array(20)),
    makeChunk('raWa', initPayload),
    makeChunk('IEND', new Uint8Array(0))
  );

  const result = new Uint8Array(stripPngHeader(apng.buffer));
  assert.equal(result.byteLength, initPayload.byteLength);
  assert.deepEqual(result, initPayload);
});

test('extracts exact fMP4 media segment from APNG raWa chunk', () => {
  const mediaPayload = new Uint8Array([
    0x00, 0x00, 0x00, 0x14, 0x73, 0x74, 0x79, 0x70, 0x6d, 0x73, 0x64, 0x68,
    0x00, 0x00, 0x00, 0x0c, 0x6d, 0x6f, 0x6f, 0x66, 0xaa, 0xbb, 0xcc, 0xdd,
    0x00, 0x00, 0x00, 0x0c, 0x6d, 0x64, 0x61, 0x74, 0x11, 0x22, 0x33, 0x44,
  ]);

  const apng = concatBytes(
    PNG_SIG,
    makeChunk('IHDR', new Uint8Array(13)),
    makeChunk('acTL', new Uint8Array(8)),
    makeChunk('IDAT', new Uint8Array(16)),
    makeChunk('raWa', mediaPayload),
    makeChunk('IEND', new Uint8Array(0))
  );

  const result = new Uint8Array(stripPngHeader(apng.buffer));
  assert.equal(result.byteLength, mediaPayload.byteLength);
  assert.deepEqual(result, mediaPayload);
});

test('strips legacy PNG header and returns bytes after IEND', () => {
  const trailer = new Uint8Array([
    0x00, 0x00, 0x00, 0x10, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x6d,
    0x00, 0x00, 0x02, 0x00,
  ]);

  const wrapped = concatBytes(
    PNG_SIG,
    makeChunk('IHDR', new Uint8Array(13)),
    makeChunk('IDAT', new Uint8Array(8)),
    makeChunk('IEND', new Uint8Array(0)),
    trailer
  );

  const result = new Uint8Array(stripPngHeader(wrapped.buffer));
  assert.equal(result.byteLength, trailer.byteLength);
  assert.deepEqual(result, trailer);
});

test('returns non-PNG buffers unchanged', () => {
  const plainMp4 = new Uint8Array([
    0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x35,
  ]);
  const outMp4 = new Uint8Array(stripPngHeader(plainMp4.buffer));
  assert.deepEqual(outMp4, plainMp4);

  const plainTs = new Uint8Array(400);
  plainTs[0] = 0x47;
  plainTs[188] = 0x47;
  plainTs[376] = 0x47;
  const outTs = new Uint8Array(stripPngHeader(plainTs.buffer));
  assert.deepEqual(outTs, plainTs);
});
