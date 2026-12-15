import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFile } from 'node:fs/promises';
import { SPECIALIST_TOOLS, inBrowse } from '../src/lib/browse.ts';

const catalog = JSON.parse(await readFile(new URL('../../../../catalog/tools.json', import.meta.url), 'utf8'));
const ids = new Set(catalog.tools.map((tool) => tool.id));
const none = { favorites: new Set(), recent: new Set(), aliased: new Set(), ownerOpens: () => false };

test('every specialist tool is a real catalog tool, and most tools stay in browse', () => {
  for (const id of SPECIALIST_TOOLS) assert.ok(ids.has(id), id);
  const shown = catalog.tools.filter((tool) => inBrowse(tool.id, none));
  assert.ok(shown.length >= catalog.tools.length * 0.7, `${shown.length} of ${catalog.tools.length}`);
});

test('a specialist tool leaves browse unless the user uses it', () => {
  assert.equal(inBrowse('arcade.text.lorem', none), false);
  assert.equal(inBrowse('arcade.pdf.merge', none), true);
  for (const kept of [
    { ...none, favorites: new Set(['arcade.text.lorem']) },
    { ...none, recent: new Set(['arcade.text.lorem']) },
    { ...none, aliased: new Set(['arcade.text.lorem']) },
  ]) assert.equal(inBrowse('arcade.text.lorem', kept), true);
});

test('a tool another installed app owns leaves browse; without the owner it stays', () => {
  const lens = { ...none, ownerOpens: (id) => id === 'arcade.screen.ocr' };
  assert.equal(inBrowse('arcade.screen.ocr', lens), false);
  assert.equal(inBrowse('arcade.screen.ocr', none), true);
  assert.equal(inBrowse('arcade.screen.ocr', { ...lens, favorites: new Set(['arcade.screen.ocr']) }), true);
  assert.equal(inBrowse('arcade.screen.recorder', lens), true);
});
