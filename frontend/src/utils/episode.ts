/**
 * Parses a numeric episode index from an episode slug (`tap-1`, `s2-tap-5`, `s02e05`)
 * or display name (`Tập 5`, `Full`). Prioritizes explicit episode patterns after a
 * season prefix so `s2-tap-5` resolves to `5` instead of `2`.
 */
export function parseEpisodeNumber(epSlug?: string, epName?: string): number {
  if (epSlug) {
    const seasonEpMatch = epSlug.match(/^s\d+[-_\s]*(?:e|tap|ep)[-_\s]*(\d+)/i);
    if (seasonEpMatch) {
      const parsed = parseInt(seasonEpMatch[1], 10);
      if (!isNaN(parsed) && parsed > 0) return parsed;
    }
    const tapMatch = epSlug.match(/(?:tap|ep|e)[-_]?(\d+)/i);
    if (tapMatch) {
      const parsed = parseInt(tapMatch[1], 10);
      if (!isNaN(parsed) && parsed > 0) return parsed;
    }
    const match = epSlug.match(/\d+/);
    if (match) {
      const parsed = parseInt(match[0], 10);
      if (!isNaN(parsed) && parsed > 0) return parsed;
    }
  }
  if (epName) {
    const seasonEpMatch = epName.match(/s\d+[-_\s]*(?:e|tap|tập|ep)[-_\s]*(\d+)/i);
    if (seasonEpMatch) {
      const parsed = parseInt(seasonEpMatch[1], 10);
      if (!isNaN(parsed) && parsed > 0) return parsed;
    }
    const tapMatch = epName.match(/(?:tập|tap|ep|episode)\s*(\d+)/i);
    if (tapMatch) {
      const parsed = parseInt(tapMatch[1], 10);
      if (!isNaN(parsed) && parsed > 0) return parsed;
    }
    const match = epName.match(/\d+/);
    if (match) {
      const parsed = parseInt(match[0], 10);
      if (!isNaN(parsed) && parsed > 0) return parsed;
    }
  }
  return 1;
}
