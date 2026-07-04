/** Plus long préfixe commun (indices caractères UTF-16, cohérents avec JS string indexing). */
export function longestCommonPrefixLength(a: string, b: string): number {
  const lim = Math.min(a.length, b.length);
  let i = 0;
  while (i < lim && a.charCodeAt(i) === b.charCodeAt(i)) {
    i++;
  }
  return i;
}

/** Applique LCP entre l’ancien affichage et le nouveau texte entrant (anticorruption clignotement). */
export function mergeWithStablePrefix(prevDisplay: string, incoming: string): string {
  const clean = sanitizeTranscriptText(incoming);
  if (!prevDisplay) {
    return clean;
  }
  const lcp = longestCommonPrefixLength(prevDisplay, clean);
  return prevDisplay.slice(0, lcp) + clean.slice(lcp);
}

export function sanitizeTranscriptText(s: string, maxChars = 50_000): string {
  try {
    const n = s.normalize("NFC");
    return n
      .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F]/g, "")
      .slice(0, maxChars);
  } catch {
    return s.slice(0, maxChars);
  }
}
