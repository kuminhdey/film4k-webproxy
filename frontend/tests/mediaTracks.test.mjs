import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

function loadMediaTracks() {
  const sourcePath = new URL('../src/utils/mediaTracks.ts', import.meta.url);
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
  isVietnameseTrack,
  isEnglishTrack,
  selectBestAudioTrack,
  sortTracksForDisplay,
  getTrackLanguageBadge,
  findPreferredAudioGroupLevelIndex,
  filterAudioTracksForVietnameseOnly,
  filterSubtitleTracksForVietnameseOnly,
} = loadMediaTracks();

test('isVietnameseTrack detects Vietnamese labels and rejects false-positive substrings', () => {
  assert.equal(isVietnameseTrack('Lac-Phi - FILM4K.PL', 'vie'), true);
  assert.equal(isVietnameseTrack('Vietnamese', 'vie'), true);
  assert.equal(isVietnameseTrack('Thuyết minh AI', undefined), true);
  assert.equal(isVietnameseTrack('Lồng tiếng Nam', 'und'), true);
  assert.equal(isVietnameseTrack('Audio VI', undefined), true);
  assert.equal(isVietnameseTrack('Audio (VN)', undefined), true);

  // Must not false-positive on "vi" inside unrelated words
  assert.equal(isVietnameseTrack('Latvian', 'lav'), false);
  assert.equal(isVietnameseTrack('Serbian (Latin)', 'srp'), false);
  assert.equal(isVietnameseTrack('Video Description', 'eng'), false);
  assert.equal(isVietnameseTrack('Slovak', 'slo'), false);
  assert.equal(isVietnameseTrack('Spanish', 'spa'), false);
});

test('isEnglishTrack detects English language codes and names', () => {
  assert.equal(isEnglishTrack('English (United States) (Stereo) (ENG)', 'eng'), true);
  assert.equal(isEnglishTrack('Tiếng Anh', 'und'), true);
  assert.equal(isEnglishTrack('Audio EN', 'en-US'), true);
  assert.equal(isEnglishTrack('Spanish', 'spa'), false);
});

test('selectBestAudioTrack picks English over Spanish DEFAULT=YES on Harry Potter Ep 1 fixture', () => {
  const ep1Tracks = Array.from({ length: 40 }, (_, i) => ({
    id: i,
    name: i === 0 ? 'Spanish' : `Track ${i}`,
    lang: i === 0 ? 'spa' : 'cze',
    default: i === 0,
    channels: '2',
  }));
  ep1Tracks[34] = {
    id: 34,
    name: 'English (United States) (Stereo) (ENG)',
    lang: 'eng',
    default: false,
    channels: '2',
  };

  assert.equal(selectBestAudioTrack(ep1Tracks, null), 34);
});

test('selectBestAudioTrack picks Vietnamese Lac-Phi - FILM4K.PL on Harry Potter Ep 2 fixture', () => {
  const ep2Tracks = Array.from({ length: 62 }, (_, i) => ({
    id: i,
    name: i === 0 ? 'Spanish' : `Track ${i}`,
    lang: i === 0 ? 'spa' : 'eng',
    default: i === 0,
    channels: '2',
  }));
  ep2Tracks[61] = {
    id: 61,
    name: 'Lac-Phi - FILM4K.PL',
    lang: 'vie',
    default: false,
    channels: '2',
  };

  assert.equal(selectBestAudioTrack(ep2Tracks, null), 61);
});

test('sortTracksForDisplay pins Vietnamese first and English second while preserving IDs', () => {
  const tracks = [
    { id: 0, name: 'Spanish', lang: 'spa', isSupported: true },
    { id: 5, name: 'English (US)', lang: 'eng', isSupported: true },
    { id: 8, name: 'Czech (6ch EAC3)', lang: 'cze', isSupported: false },
    { id: 61, name: 'Lac-Phi - FILM4K.PL', lang: 'vie', isSupported: true },
    { id: 2, name: 'Japanese', lang: 'jpn', isSupported: true },
  ];

  const sorted = sortTracksForDisplay(tracks);
  assert.deepEqual(
    sorted.map((t) => t.id),
    [61, 5, 0, 2, 8]
  );
});

test('getTrackLanguageBadge returns language badge only when name omits language', () => {
  assert.equal(getTrackLanguageBadge('Lac-Phi - FILM4K.PL', 'vie'), 'Tiếng Việt');
  assert.equal(getTrackLanguageBadge('Vietnamese', 'vie'), null);
  assert.equal(getTrackLanguageBadge('Tiếng Việt (Thuyết minh)', 'vie'), null);
  assert.equal(getTrackLanguageBadge('US Track', 'eng'), 'Tiếng Anh');
  assert.equal(getTrackLanguageBadge('English (United States)', 'eng'), null);
  assert.equal(getTrackLanguageBadge('Spanish', 'spa'), null);
});

test('findPreferredAudioGroupLevelIndex switches from aud-ec3 to aud when Vietnamese audio exists in aud', () => {
  const levels = [
    { audioGroupId: 'aud-ec3', audioCodec: 'ec-3', height: 1740 },
    { audioGroupId: 'aud', audioCodec: 'mp4a.40.2', height: 874 },
    { audioGroupId: 'aud', audioCodec: 'mp4a.40.2', height: 1740 },
  ];
  const activeEc3Tracks = [
    { id: 0, name: 'Czech (6ch EAC3)', lang: 'cze', groupId: 'aud-ec3', channels: '6' },
  ];
  const allAudioTracks = [
    ...activeEc3Tracks,
    { id: 61, name: 'Lac-Phi - FILM4K.PL', lang: 'vie', groupId: 'aud', channels: '2' },
  ];

  assert.equal(
    findPreferredAudioGroupLevelIndex(levels, allAudioTracks, activeEc3Tracks),
    2
  );
  // Already active Vietnamese track -> returns -1
  assert.equal(
    findPreferredAudioGroupLevelIndex(levels, allAudioTracks, allAudioTracks),
    -1
  );
});

test('filterAudioTracksForVietnameseOnly keeps VI plus 1 original audio when dubbed', () => {
  const dubbedTracks = [
    { id: 0, name: 'English (Stereo)', lang: 'eng', isSupported: true, channels: '2' },
    { id: 1, name: 'Lac-Phi - FILM4K.PL', lang: 'vie', isSupported: true, channels: '2' },
    { id: 2, name: 'Spanish', lang: 'spa', isSupported: true, channels: '2' },
  ];
  assert.deepEqual(
    filterAudioTracksForVietnameseOnly(dubbedTracks).map((t) => t.id),
    [1, 0]
  );

  const vietnameseOriginalTracks = [
    { id: 0, name: 'Vietnamese [Original] (Stereo)', lang: 'vie', isSupported: true, channels: '2' },
    { id: 1, name: 'English (Dub)', lang: 'eng', isSupported: true, channels: '2' },
  ];
  assert.deepEqual(
    filterAudioTracksForVietnameseOnly(vietnameseOriginalTracks).map((t) => t.id),
    [0]
  );

  const subOnlyTracks = [
    { id: 0, name: 'Spanish', lang: 'spa', default: true, isSupported: true, channels: '2' },
    { id: 1, name: 'Czech', lang: 'cze', isSupported: true, channels: '2' },
    { id: 2, name: 'English (Stereo)', lang: 'eng', isSupported: true, channels: '2' },
  ];
  assert.deepEqual(
    filterAudioTracksForVietnameseOnly(subOnlyTracks).map((t) => t.id),
    [2]
  );
});

test('filterSubtitleTracksForVietnameseOnly returns only Vietnamese subtitles or empty', () => {
  const subs = [
    { id: 0, name: 'Spanish', lang: 'spa' },
    { id: 1, name: 'Vietnamese', lang: 'vie' },
    { id: 2, name: 'Latvian', lang: 'lav' },
    { id: 3, name: 'SDT', lang: 'vie' },
  ];
  assert.deepEqual(
    filterSubtitleTracksForVietnameseOnly(subs).map((t) => t.id),
    [1, 3]
  );

  const foreignOnlySubs = [
    { id: 0, name: 'English', lang: 'eng' },
    { id: 1, name: 'Polish', lang: 'pol' },
  ];
  assert.deepEqual(filterSubtitleTracksForVietnameseOnly(foreignOnlySubs), []);
});

test('handles NFD Vietnamese text, custom studio labels, and avoids Lithuanian LT false positive', () => {
  // Real case from Film4k: dream-in-red-mansions has NFD text + LANGUAGE="und"
  assert.equal(isVietnameseTrack('Thuy\u00ea\u0301t minh (Thu Hi\u1ec1n)', 'und'), true);
  assert.equal(isVietnameseTrack('ADT (Stereo)', 'vie'), true);
  assert.equal(isVietnameseTrack('VAV (Stereo)', 'vie'), true);
  assert.equal(isVietnameseTrack('3cTWeB @ 3ChangTrai.com', 'vie'), true);
  assert.equal(isVietnameseTrack('SDT', 'vie'), true);
  assert.equal(isVietnameseTrack('Film4k.net', 'vie'), true);

  assert.equal(getTrackLanguageBadge('ADT (Stereo)', 'vie'), 'Tiếng Việt');
  assert.equal(getTrackLanguageBadge('VAV (Stereo)', 'vie'), 'Tiếng Việt');
  assert.equal(getTrackLanguageBadge('3cTWeB @ 3ChangTrai.com', 'vie'), 'Tiếng Việt');
  assert.equal(getTrackLanguageBadge('SDT', 'vie'), 'Tiếng Việt');
  assert.equal(getTrackLanguageBadge('Film4k.net', 'vie'), 'Tiếng Việt');
  assert.equal(getTrackLanguageBadge('Thuyết Minh', 'vie'), null);
  assert.equal(getTrackLanguageBadge('Lồng Tiếng', 'vie'), null);
  assert.equal(getTrackLanguageBadge('Việt Nam - Film4k.Net', 'vie'), null);

  // Must not false-positive Lithuanian (LT)
  assert.equal(isVietnameseTrack('Lithuanian (LT)', 'lit'), false);
});
