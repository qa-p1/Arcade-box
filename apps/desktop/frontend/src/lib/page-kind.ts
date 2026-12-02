// Which page a tool gets in the Island, worked out from its catalog entry so a new tool lands on the right
// page with no code of its own:
//   live      typed text (or nothing) in, text out, on this device: the result shows as you type, no Run button
//   files     files or folders in: drop area, main options, More options, save to, results with Open
//   download  a link in, files out: link, then a preview card, then Download
//   action    one press does it (screen captures, paste, window pin, system info): a big button and its status
//   view      a running view of its own (timer, clipboard history)
//   form      everything else: input, options, Run
// `live` mirrors `catalog::is_previewable` in arcade-core, which refuses a live run for anything else.
import type { ToolSummary } from './contracts';

export type PageKind = 'live' | 'files' | 'download' | 'action' | 'view' | 'form';

const VIEWS = new Set(['arcade.system.clipboard-history', 'arcade.utility.timer']);
/** A fresh draw each time, so not a new one per keystroke. */
const NOT_LIVE = new Set(['arcade.utility.random', 'arcade.utility.timer']);

export function isLiveTool(tool: ToolSummary): boolean {
  const kind = tool.ui?.input.kind;
  return tool.id.startsWith('arcade.')
    && tool.status === 'implemented'
    && tool.privacyClass === 'LOCAL'
    && (kind === 'none' || kind === 'text')
    && tool.outputs.length > 0
    && tool.outputs.every((output) => output.startsWith('text/') || output.startsWith('structured/'))
    && tool.category !== 'System'
    && tool.category !== 'Screen & Capture'
    && !NOT_LIVE.has(tool.id);
}

export function pageKind(tool: ToolSummary): PageKind {
  if (VIEWS.has(tool.id)) return 'view';
  const kind = tool.ui?.input.kind;
  if (kind === 'file' || kind === 'files' || kind === 'folder') return 'files';
  if (tool.category === 'Downloads') return 'download';
  if (tool.category === 'Screen & Capture' || (tool.category === 'System' && kind !== 'text')) return 'action';
  if (isLiveTool(tool)) return 'live';
  return 'form';
}
