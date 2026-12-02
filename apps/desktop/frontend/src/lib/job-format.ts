// How a job's progress reads on its card: sizes, speed and time left the way people say them, and a time left
// worked out from how fast the bar moves when the tool can't say.
import type { JobDetail, JobSnapshot } from './contracts';

export function sizeText(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '';
  if (bytes < 1000) return `${Math.round(bytes)} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) { value /= 1000; unit += 1; }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

export function timeLeftText(seconds: number): string {
  const s = Math.round(seconds);
  if (!Number.isFinite(s) || s < 0) return '';
  if (s < 2) return 'almost done';
  if (s < 60) return `${s} s left`;
  if (s < 3600) return `${Math.ceil(s / 60)} min left`;
  return `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min left`;
}

/** Time left from two readings of the bar, once it has moved enough to say; null until then. */
export function estimateSecondsLeft(first: { at: number; progress: number }, now: { at: number; progress: number }): number | null {
  const moved = now.progress - first.progress;
  const elapsed = (now.at - first.at) / 1000;
  if (moved < 0.02 || elapsed < 3 || now.progress >= 1) return null;
  return (elapsed / moved) * (1 - now.progress);
}

/** The numbers line under the bar: "120 MB of 287 MB · 4.1 MB/s · 40 s left". Empty when there is nothing to say. */
export function statsText(detail: JobDetail | undefined, estimated: number | null): string {
  const parts: string[] = [];
  if (detail?.doneBytes != null && detail.totalBytes) parts.push(`${sizeText(detail.doneBytes)} of ${sizeText(detail.totalBytes)}`);
  else if (detail?.doneBytes != null) parts.push(sizeText(detail.doneBytes));
  if (detail?.bytesPerSecond) parts.push(`${sizeText(detail.bytesPerSecond)}/s`);
  const left = detail?.secondsLeft ?? estimated;
  if (left != null) parts.push(timeLeftText(left));
  return parts.filter(Boolean).join(' · ');
}

/** Files and saved items a finished job made, which its card can open or show in their folder. */
export function jobOutputTokens(job: JobSnapshot): string[] {
  return (job.result?.outputs ?? []).filter((output) => output.kind === 'artifact' || output.kind === 'file').map((output) => output.value);
}
