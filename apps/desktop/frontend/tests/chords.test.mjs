import assert from 'node:assert/strict';
import test from 'node:test';

// chords.ts listens on window when it loads; Node has none, so give it one first.
globalThis.window = new EventTarget();
const { chordFromEvent } = await import('../src/lib/chords.ts');
const key = (type, init) => Object.assign(new Event(type), { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...init });

test('Super is recorded when the engine leaves metaKey off (WebKitGTK)', () => {
  const superDown = key('keydown', { key: 'Super', code: 'OSLeft' });
  window.dispatchEvent(superDown);
  assert.equal(chordFromEvent(superDown), null, 'Super alone is a modifier, not a chord');
  assert.equal(chordFromEvent(key('keydown', { key: 'k', code: 'KeyK', altKey: true })), 'Alt+Super+K');
  window.dispatchEvent(key('keyup', { key: 'Super', code: 'OSLeft' }));
  assert.equal(chordFromEvent(key('keydown', { key: 'k', code: 'KeyK', altKey: true })), 'Alt+K');
});

test('a Super keyup the page never saw is forgotten when the window loses focus', () => {
  window.dispatchEvent(key('keydown', { key: 'Super', code: 'OSLeft' }));
  window.dispatchEvent(new Event('blur'));
  assert.equal(chordFromEvent(key('keydown', { key: 'k', code: 'KeyK', ctrlKey: true })), 'Ctrl+K');
});

test('engines that set metaKey still record Super', () => {
  assert.equal(chordFromEvent(key('keydown', { key: 'Meta', code: 'MetaLeft', metaKey: true })), null);
  assert.equal(chordFromEvent(key('keydown', { key: '/', code: 'Slash', metaKey: true })), 'Super+Slash');
});
