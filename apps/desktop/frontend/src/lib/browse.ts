/**
 * What the dashboard's browse view lists (docs/user/tools.md, "What browse shows").
 *
 * Browse is the everyday set. Two kinds of tool leave it, and both stay one search away (the Island and the
 * dashboard's search find every tool) and come back with "Show all tools":
 * - specialist tools most people need rarely ({@link SPECIALIST_TOOLS});
 * - tools whose verb another installed Arcade app owns (Lens's screen tools, Clipboard's history), which open
 *   that app anyway.
 * A tool you use never leaves: a favorite, a tool in your recent history, or one with an alias always stays.
 */

/** Specialist tools: kept, searchable, but out of the browse view by default. */
export const SPECIALIST_TOOLS: readonly string[] = [
  'arcade.text.lorem',
  'arcade.text.template',
  'arcade.text.json-query',
  'arcade.text.statistics',
  'arcade.developer.cron',
  'arcade.developer.jwt',
  'arcade.developer.identifier',
  'arcade.network.rdap',
  'arcade.web.request',
  'arcade.web.markdown',
  'arcade.web.snapshot',
  'arcade.image.favicon',
  'arcade.image.passport',
  'arcade.image.compare',
  'arcade.image.palette',
  'arcade.video.frames',
  'arcade.video.inspect',
  'arcade.audio.silence',
  'arcade.audio.metadata',
  'arcade.audio.speed-pitch',
  'arcade.convert.loan',
  'arcade.convert.percentage',
  'arcade.barcode.batch',
  'arcade.barcode.barcode-generate',
  'arcade.files.compare',
  'arcade.utility.random',
  'arcade.screen.ruler',
];

const specialist = new Set(SPECIALIST_TOOLS);

export interface BrowseContext {
  favorites: ReadonlySet<string>;
  /** Tools in the recent history. */
  recent: ReadonlySet<string>;
  /** Tools with a custom alias. */
  aliased: ReadonlySet<string>;
  /** Another installed Arcade app opens in this tool's place. */
  ownerOpens: (toolId: string) => boolean;
}

/** Whether a tool shows in the browse view (with "Show all tools" off and no search). */
export function inBrowse(toolId: string, context: BrowseContext): boolean {
  if (context.favorites.has(toolId) || context.recent.has(toolId) || context.aliased.has(toolId)) return true;
  return !specialist.has(toolId) && !context.ownerOpens(toolId);
}
