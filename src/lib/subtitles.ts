/**
 * Helpers d'export de transcripts timestampés vers les formats sous-titres
 * standard SRT (SubRip) et VTT (WebVTT).
 *
 * Tous les timestamps en entrée sont en **millisecondes absolues** depuis le
 * début de la session (ou du fichier).
 */

export type TranscriptSegment = {
  start_ms: number;
  end_ms: number;
  text: string;
};

const pad2 = (n: number) => n.toString().padStart(2, "0");
const pad3 = (n: number) => n.toString().padStart(3, "0");

/** Format `HH:MM:SS,mmm` (séparateur virgule) attendu par SRT. */
function msToSrtTime(ms: number): string {
  const total = Math.max(0, Math.floor(ms));
  const h = Math.floor(total / 3_600_000);
  const m = Math.floor((total % 3_600_000) / 60_000);
  const s = Math.floor((total % 60_000) / 1000);
  const millis = total % 1000;
  return `${pad2(h)}:${pad2(m)}:${pad2(s)},${pad3(millis)}`;
}

/** Format `HH:MM:SS.mmm` (séparateur point) attendu par WebVTT. */
function msToVttTime(ms: number): string {
  const total = Math.max(0, Math.floor(ms));
  const h = Math.floor(total / 3_600_000);
  const m = Math.floor((total % 3_600_000) / 60_000);
  const s = Math.floor((total % 60_000) / 1000);
  const millis = total % 1000;
  return `${pad2(h)}:${pad2(m)}:${pad2(s)}.${pad3(millis)}`;
}

/**
 * Filtre les segments inutilisables (texte vide, durée nulle ou négative)
 * et garantit que `end > start` (ajoute 100 ms au minimum si besoin pour que
 * le rendu vidéo affiche la ligne).
 */
function sanitizeSegments(segments: TranscriptSegment[]): TranscriptSegment[] {
  return segments
    .map((s) => ({
      start_ms: Math.max(0, s.start_ms),
      end_ms: Math.max(s.start_ms + 100, s.end_ms),
      text: s.text.trim(),
    }))
    .filter((s) => s.text.length > 0);
}

export function segmentsToSrt(segments: TranscriptSegment[]): string {
  const clean = sanitizeSegments(segments);
  const blocks = clean.map((s, i) => {
    const idx = i + 1;
    return `${idx}\n${msToSrtTime(s.start_ms)} --> ${msToSrtTime(s.end_ms)}\n${s.text}\n`;
  });
  // Termine par une ligne vide (convention SubRip).
  return blocks.join("\n");
}

export function segmentsToVtt(segments: TranscriptSegment[]): string {
  const clean = sanitizeSegments(segments);
  const blocks = clean.map(
    (s) => `${msToVttTime(s.start_ms)} --> ${msToVttTime(s.end_ms)}\n${s.text}\n`,
  );
  return `WEBVTT\n\n${blocks.join("\n")}`;
}
