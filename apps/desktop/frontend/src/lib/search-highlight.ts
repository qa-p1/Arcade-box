/** One run of a search row's text: `match` marks the characters the query found. */
export interface HighlightSegment {
  text: string;
  match: boolean;
}

/** The query's words as the search sees them: lower case, punctuation as spaces. */
function queryWords(query: string): string[] {
  return [...new Set(query.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim().split(' ').filter(Boolean))];
}

function isWordStart(text: string, index: number): boolean {
  return index === 0 || !/[\p{L}\p{N}]/u.test(text[index - 1]);
}

/**
 * Splits `text` into plain and matched runs for the query's words, as Box's search matches them: where a word
 * starts first (so `ip` marks "IP", not the "ip" in "Clipboard"), otherwise anywhere. The runs join back into
 * `text` unchanged. Case-insensitive; one lower-case character per character, so indexes line up.
 */
export function highlightSegments(text: string, query: string): HighlightSegment[] {
  if (!text) return [];
  const words = queryWords(query);
  const lower = text.toLowerCase();
  // toLowerCase can change length for a few characters (e.g. İ); then mark nothing rather than the wrong letters.
  if (!words.length || lower.length !== text.length) return [{ text, match: false }];
  const marked = new Array<boolean>(text.length).fill(false);
  for (const word of words) {
    const starts: number[] = [];
    for (let at = lower.indexOf(word); at !== -1; at = lower.indexOf(word, at + 1)) starts.push(at);
    if (!starts.length) continue;
    const atWordStart = starts.filter((at) => isWordStart(text, at));
    for (const at of atWordStart.length ? atWordStart : starts.slice(0, 1)) {
      for (let i = at; i < at + word.length; i += 1) marked[i] = true;
    }
  }
  const segments: HighlightSegment[] = [];
  for (let i = 0; i < text.length; i += 1) {
    const last = segments[segments.length - 1];
    if (last && last.match === marked[i]) last.text += text[i];
    else segments.push({ text: text[i], match: marked[i] });
  }
  return segments;
}
