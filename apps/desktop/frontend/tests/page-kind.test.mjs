import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

import { isLiveTool, pageKind } from '../src/lib/page-kind.ts';
import { defaultUiValues, isUiControlVisible } from '../src/lib/standard-ui.ts';

const tools = JSON.parse(readFileSync(new URL('../../../../catalog/tools.json', import.meta.url), 'utf8')).tools;
const kinds = ['live', 'files', 'download', 'action', 'view', 'form'];

test('every tool gets one of the known pages', () => {
  for (const tool of tools) assert.ok(kinds.includes(pageKind(tool)), `${tool.id} → ${pageKind(tool)}`);
});

test('pages follow what a tool takes and gives, not its name', () => {
  const kindOf = (id) => pageKind(tools.find((tool) => tool.id === id));
  assert.equal(kindOf('arcade.text.case'), 'live');
  assert.equal(kindOf('arcade.convert.loan'), 'live');
  assert.equal(kindOf('arcade.image.resize'), 'files');
  assert.equal(kindOf('arcade.files.rename'), 'files');
  assert.equal(kindOf('arcade.web.downloader'), 'download');
  assert.equal(kindOf('arcade.screen.ocr'), 'action');
  assert.equal(kindOf('arcade.utility.timer'), 'view');
  // Online, makes a file, or a fresh draw each time: never live.
  assert.equal(kindOf('arcade.convert.currency'), 'form');
  assert.equal(kindOf('arcade.barcode.qr-generate'), 'form');
  assert.equal(kindOf('arcade.utility.random'), 'form');
});

test('a new tool of a known shape lands on the right page with no code of its own', () => {
  const base = { status: 'implemented', privacyClass: 'LOCAL', inputs: ['text/plain'], aliases: [], description: '' };
  assert.equal(pageKind({ ...base, id: 'arcade.text.new', category: 'Text & Data', outputs: ['text/plain'], ui: { version: 1, input: { kind: 'text', label: 'Text' }, controls: [] } }), 'live');
  assert.equal(pageKind({ ...base, id: 'arcade.text.online', category: 'Text & Data', privacyClass: 'NETWORK', outputs: ['text/plain'], ui: { version: 1, input: { kind: 'text', label: 'Text' }, controls: [] } }), 'form');
  assert.equal(pageKind({ ...base, id: 'arcade.image.new', category: 'Images', outputs: ['file/image'], ui: { version: 1, input: { kind: 'files', label: 'Images' }, controls: [] } }), 'files');
  assert.equal(pageKind({ ...base, id: 'plugin.someone.text', category: 'Text & Data', outputs: ['text/plain'], ui: { version: 1, input: { kind: 'text', label: 'Text' }, controls: [] } }), 'form');
});

// The same list as `catalog::tests::live_tools_match_the_island` in arcade-core, which runs them live.
test('the live tools are the ones arcade-core runs live', () => {
  assert.deepEqual(tools.filter(isLiveTool).map((tool) => tool.id).sort(), [
    'arcade.convert.calculator', 'arcade.convert.color', 'arcade.convert.date-duration', 'arcade.convert.loan',
    'arcade.convert.percentage', 'arcade.convert.time-zone', 'arcade.convert.units', 'arcade.developer.cron',
    'arcade.developer.hash', 'arcade.developer.identifier', 'arcade.developer.jwt', 'arcade.developer.regex',
    'arcade.security.password', 'arcade.text.case', 'arcade.text.clean', 'arcade.text.diff', 'arcade.text.extract',
    'arcade.text.json-query', 'arcade.text.lorem', 'arcade.text.statistics', 'arcade.text.structured',
    'arcade.text.template', 'arcade.utility.emoji',
  ]);
});

// A page shows at most four main choices (plus on/off switches and Save to); the rest go under More options.
// Redact's area is one box of four numbers.
test('no tool opens with a wall of options', () => {
  const area = new Set(['arcade.image.redact']);
  for (const tool of tools) {
    if (!tool.ui || area.has(tool.id)) continue;
    const values = defaultUiValues(tool.ui);
    const shown = (tool.ui.controls ?? []).filter((control) => !control.advanced && control.type !== 'directory' && isUiControlVisible(control, values));
    const choices = shown.filter((control) => control.type !== 'toggle');
    assert.ok(choices.length <= 4, `${tool.id} opens with ${choices.length} choices: ${choices.map((control) => control.key).join(', ')}`);
    assert.ok(shown.length <= 6, `${tool.id} opens with ${shown.length} options`);
  }
});
