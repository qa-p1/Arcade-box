// Errors in plain words, each with what to do next. Tools and the programs behind them (yt-dlp, ffmpeg, qpdf,
// curl) report problems in their own terms; the page shows this instead. A message nothing here knows is kept.
// The list is plain-errors.json, which Box's job notifications read too (src-tauri/src/job_notice.rs).
import list from './plain-errors.json';

const rules = (list as { pattern: string; message: string }[]).map(({ pattern, message }) => [new RegExp(pattern, 'i'), message] as const);

export function plainError(message: string): string {
  const text = message.trim();
  for (const [pattern, plain] of rules) {
    const match = text.match(pattern);
    if (match) return plain.replace('$1', match[1] ?? '');
  }
  return text;
}
