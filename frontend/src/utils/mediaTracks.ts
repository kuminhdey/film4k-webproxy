export interface RawMediaTrack {
  id?: number;
  name?: string;
  lang?: string;
  default?: boolean;
  groupId?: string;
  channels?: string | number;
  codec?: string;
  attrs?: {
    CHANNELS?: string;
    CODECS?: string;
    'GROUP-ID'?: string;
  };
}

export const foldVietnameseToAscii = (input: string): string =>
  (input || '')
    .replace(/đ/g, 'd')
    .replace(/Đ/g, 'D')
    .normalize('NFKD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .trim();

export const hasVietnameseSpecificChars = (input: string): boolean =>
  /[ăắằẳẵặảãạấầẩẫậđẻẽẹếềểễệỉĩịỏõọốồổỗộơớờởỡợủũụưứừửữựỷỹỵ\u0309\u0323\u031B]/i.test(
    input || ''
  );

const STRONG_VI_PHRASES = [
  'viet',
  'tieng viet',
  'thuyet minh',
  'thuyetminh',
  'long tieng',
  'longtieng',
  'vietsub',
  'sub viet',
  'phu de viet',
  'giong nam',
  'giong nu',
  'lac phi',
  'lac-phi',
];

const STUDIO_VI_KEYWORDS = [
  'uslt',
  'ffvn',
  'sanyang',
  'sctv',
  'htv',
  'vtc9',
  'vieon',
  '3changtrai',
];

const hasStandaloneToken = (text: string, tokens: string[]): boolean => {
  const parts = text.split(/[^a-z0-9]+/).filter(Boolean);
  return parts.some((p) => tokens.includes(p));
};

export const isVietnameseTrack = (name: string, lang?: string): boolean => {
  const l = (lang || '').trim().toLowerCase();
  if (
    l === 'vi' ||
    l === 'vie' ||
    l === 'vn' ||
    l.startsWith('vi-') ||
    l.startsWith('vie-')
  ) {
    return true;
  }

  const folded = foldVietnameseToAscii(name || '');
  if (STRONG_VI_PHRASES.some((p) => folded.includes(p))) {
    return true;
  }

  const langUnset =
    !l || l === 'und' || l === 'zxx' || l === 'mul' || l === 'mis';
  if (langUnset) {
    if (hasVietnameseSpecificChars(name || '')) {
      return true;
    }
    if (STUDIO_VI_KEYWORDS.some((k) => folded.includes(k))) {
      return true;
    }
    if (
      hasStandaloneToken(folded, [
        'vi',
        'vie',
        'vn',
        'tm',
        'lt',
        'vtv',
        'vav',
        'adt',
      ])
    ) {
      return true;
    }
  } else if (hasStandaloneToken(folded, ['vi', 'vie', 'vn'])) {
    return true;
  }

  return false;
};

export const isOriginalTrack = (name: string): boolean =>
  /\[original\]|\(original\)|\[g[oố]c\]|\(g[oố]c\)/i.test(name || '');

export const isDescriptiveTrack = (name: string): boolean =>
  /\[descriptive\]|\(descriptive\)|audio description/i.test(name || '');

export const isEnglishTrack = (name: string, lang?: string): boolean => {
  const l = (lang || '').trim().toLowerCase();
  const n = (name || '').trim().toLowerCase();
  if (l === 'en' || l === 'eng' || l.startsWith('en-') || l.startsWith('eng-')) {
    return true;
  }
  return /\b(eng|english)\b|tiếng anh|tieng anh/i.test(n);
};

export const isAudioTrackBrowserSupported = (
  _trackName: string,
  channels?: string | number,
  codec?: string
): boolean => {
  if (typeof window === 'undefined' || !window.MediaSource) {
    return true;
  }

  const codecLower = (codec || '').toLowerCase();
  const channelsStr = String(channels || '').trim();

  if (
    channelsStr === '1' ||
    channelsStr === '2' ||
    codecLower.startsWith('mp4a') ||
    codecLower.includes('mp4a.40.2') ||
    codecLower.includes('mp4a.40.5')
  ) {
    return true;
  }

  const isAc3Codec =
    codecLower.includes('ac-3') ||
    codecLower.includes('ec-3') ||
    codecLower.includes('ac3') ||
    codecLower.includes('eac3');

  if (isAc3Codec) {
    try {
      const canAc3 =
        MediaSource.isTypeSupported('audio/mp4; codecs="ac-3"') ||
        MediaSource.isTypeSupported('audio/mp4; codecs="ec-3"');
      if (!canAc3) return false;
    } catch {
      return false;
    }
  }

  if (channelsStr === '8') {
    try {
      if (!MediaSource.isTypeSupported('audio/mp4; codecs="mp4a.40.2"')) {
        return false;
      }
    } catch {
      return false;
    }
  }

  return true;
};

export const selectBestAudioTrack = (
  rawTracks: RawMediaTrack[],
  savedAudioPref?: string | null
): number => {
  if (!rawTracks || rawTracks.length === 0) return 0;

  const scored = rawTracks.map((tr, index) => {
    const id = typeof tr.id === 'number' ? tr.id : index;
    const name = tr.name || tr.lang || `Audio ${index + 1}`;
    const lang = tr.lang || '';
    const channels = tr.attrs?.CHANNELS || tr.channels;
    const codec = tr.codec || tr.attrs?.CODECS;
    const isSupported = isAudioTrackBrowserSupported(name, channels, codec);
    const isVi = isVietnameseTrack(name, lang);
    const isEn = isEnglishTrack(name, lang);
    const isStereo =
      String(channels) === '2' ||
      name.toLowerCase().includes('stereo') ||
      name.toLowerCase().includes('2ch') ||
      (!name.toLowerCase().includes('8ch') &&
        !name.toLowerCase().includes('6ch') &&
        !name.toLowerCase().includes('5.1') &&
        !name.toLowerCase().includes('7.1'));

    let score = 0;
    if (isSupported) {
      score += 1000;
    } else {
      score -= 5000;
    }

    if (savedAudioPref && isSupported) {
      if (name === savedAudioPref || String(id) === savedAudioPref) {
        score += 500;
      }
    }

    if (isOriginalTrack(name)) {
      score += 350;
      if (isStereo) score += 100;
    } else if (!isVi && tr.default) {
      score += 300;
      if (isStereo) score += 80;
    } else if (!isVi && isEn) {
      score += 220;
      if (isStereo) score += 60;
    } else if (!isVi) {
      score += 180;
      if (isStereo) score += 60;
    } else {
      score += 100;
      if (isStereo) score += 40;
    }

    if (tr.default) {
      score += 30;
    }

    if (isDescriptiveTrack(name)) {
      score -= 150;
    }

    return { id, score, isSupported, name };
  });

  scored.sort((a, b) => b.score - a.score);
  return scored[0]?.id ?? 0;
};

export const sortTracksForDisplay = <
  T extends { id: number; name: string; lang?: string; isSupported?: boolean }
>(
  tracks: T[]
): T[] => {
  const rank = (t: T): number => {
    if (t.isSupported === false) return 3;
    if (isVietnameseTrack(t.name, t.lang)) return 0;
    if (isEnglishTrack(t.name, t.lang)) return 1;
    return 2;
  };
  return [...tracks].sort((a, b) => rank(a) - rank(b));
};

export const getTrackLanguageBadge = (
  name: string,
  lang?: string
): string | null => {
  const folded = foldVietnameseToAscii(name || '');
  if (
    isVietnameseTrack(name, lang) &&
    !/vietnamese|tieng viet|viet nam|thuyet minh|long tieng/.test(folded)
  ) {
    return 'Tiếng Việt';
  }
  if (
    isEnglishTrack(name, lang) &&
    !/english|tieng anh/.test(folded)
  ) {
    return 'Tiếng Anh';
  }
  return null;
};

export const findPreferredAudioGroupLevelIndex = (
  levels: Array<{ audioGroupId?: string; audioCodec?: string; height?: number }>,
  allAudioTracks: RawMediaTrack[],
  activeAudioTracks: RawMediaTrack[]
): number => {
  if (!levels || levels.length === 0 || !allAudioTracks || allAudioTracks.length === 0) {
    return -1;
  }

  const activeHasSupportedVi = activeAudioTracks.some((tr, idx) => {
    const name = tr.name || tr.lang || `Audio ${idx + 1}`;
    const channels = tr.attrs?.CHANNELS || tr.channels;
    const codec = tr.codec || tr.attrs?.CODECS;
    return (
      isVietnameseTrack(name, tr.lang) &&
      isAudioTrackBrowserSupported(name, channels, codec)
    );
  });
  if (activeHasSupportedVi) return -1;

  const viTrack = allAudioTracks.find((tr, idx) => {
    const name = tr.name || tr.lang || `Audio ${idx + 1}`;
    const channels = tr.attrs?.CHANNELS || tr.channels;
    const codec = tr.codec || tr.attrs?.CODECS;
    const groupId = tr.groupId || tr.attrs?.['GROUP-ID'];
    return (
      Boolean(groupId) &&
      isVietnameseTrack(name, tr.lang) &&
      isAudioTrackBrowserSupported(name, channels, codec)
    );
  });
  if (!viTrack) return -1;

  const viGroupId = viTrack.groupId || viTrack.attrs?.['GROUP-ID'];
  if (!viGroupId) return -1;

  const candidates = levels
    .map((lvl, index) => ({ lvl, index }))
    .filter(({ lvl }) => lvl.audioGroupId === viGroupId);
  if (candidates.length === 0) return -1;

  candidates.sort((a, b) => {
    const aEc3 = (a.lvl.audioCodec || '').toLowerCase().includes('ec-3') ? 1 : 0;
    const bEc3 = (b.lvl.audioCodec || '').toLowerCase().includes('ec-3') ? 1 : 0;
    if (aEc3 !== bEc3) return aEc3 - bEc3;
    return (b.lvl.height || 0) - (a.lvl.height || 0);
  });

  return candidates[0].index;
};

export const filterAudioTracksForVietnameseOnly = <
  T extends RawMediaTrack & {
    id: number;
    name: string;
    lang?: string;
    isSupported?: boolean;
  }
>(
  tracks: T[]
): T[] => {
  if (!tracks || tracks.length === 0) return [];
  const supportedVi = tracks.filter(
    (t) => t.isSupported !== false && isVietnameseTrack(t.name, t.lang)
  );
  const viTracks =
    supportedVi.length > 0
      ? supportedVi
      : tracks.filter((t) => isVietnameseTrack(t.name, t.lang));

  if (viTracks.length > 0) {
    if (viTracks.some((t) => isOriginalTrack(t.name))) {
      return viTracks;
    }
    const nonVi = tracks.filter((t) => !isVietnameseTrack(t.name, t.lang));
    if (nonVi.length > 0) {
      const bestOrigId = selectBestAudioTrack(nonVi, null);
      const bestOrig = nonVi.find((t) => t.id === bestOrigId) ?? nonVi[0];
      if (bestOrig && !viTracks.some((v) => v.id === bestOrig.id)) {
        return [bestOrig, ...viTracks];
      }
    }
    return viTracks;
  }

  const bestId = selectBestAudioTrack(tracks, null);
  const best = tracks.find((t) => t.id === bestId);
  return best ? [best] : [tracks[0]];
};

export const filterSubtitleTracksForVietnameseOnly = <
  T extends { id: number; name: string; lang?: string }
>(
  tracks: T[]
): T[] => {
  if (!tracks || tracks.length === 0) return [];
  return tracks.filter((t) => isVietnameseTrack(t.name, t.lang));
};
