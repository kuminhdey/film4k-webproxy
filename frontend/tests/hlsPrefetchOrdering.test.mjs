import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

test('VideoPlayer attaches HLS event listeners and media before loadSource', async () => {
  const src = await readFile(
    new URL('../src/components/VideoPlayer.tsx', import.meta.url),
    'utf8'
  );

  const manifestParsedIdx = src.indexOf('hls.on(HlsClass.Events.MANIFEST_PARSED');
  const errorListenerIdx = src.indexOf('hls.on(HlsClass.Events.ERROR');
  const attachMediaIdx = src.indexOf('hls.attachMedia(video);');
  const loadSourceIdx = src.indexOf('hls.loadSource(streamUrl);');

  assert.ok(manifestParsedIdx !== -1, 'Expected MANIFEST_PARSED listener');
  assert.ok(errorListenerIdx !== -1, 'Expected ERROR listener');
  assert.ok(attachMediaIdx !== -1, 'Expected hls.attachMedia(video)');
  assert.ok(loadSourceIdx !== -1, 'Expected hls.loadSource(streamUrl)');

  assert.ok(
    manifestParsedIdx < loadSourceIdx,
    'MANIFEST_PARSED listener must be registered before hls.loadSource(streamUrl)'
  );
  assert.ok(
    errorListenerIdx < loadSourceIdx,
    'ERROR listener must be registered before hls.loadSource(streamUrl)'
  );
  assert.ok(
    attachMediaIdx < loadSourceIdx,
    'hls.attachMedia(video) must be called before hls.loadSource(streamUrl)'
  );
});

test('Film4kPlaylistLoader defers prefetched manifest delivery asynchronously and populates context/stats', async () => {
  const src = await readFile(
    new URL('../src/utils/hlsLoader.ts', import.meta.url),
    'utf8'
  );

  assert.match(src, /this\.context\s*=\s*context;/);
  assert.match(src, /this\.stats\s*=\s*stats;/);
  assert.match(
    src,
    /const cached = consumePrefetchedManifest\(context\.url\);[\s\S]*?setTimeout\(/
  );
  assert.match(src, /if \(this\.abortedPrefetch\) return;/);
});
