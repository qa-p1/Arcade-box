import assert from 'node:assert/strict';
import test from 'node:test';

import { highlightSegments } from '../src/lib/search-highlight.ts';

const marked = (segments) => segments.filter((s) => s.match).map((s) => s.text);
const joined = (segments) => segments.map((s) => s.text).join('');

test('whole words are marked where they start a word, whatever the case', () => {
  const parts = highlightSegments('Merge PDFs', 'pdf');
  assert.deepEqual(marked(parts), ['PDF']);
  assert.equal(joined(parts), 'Merge PDFs');
});

test('each word of the query is marked, and the text is never changed', () => {
  const parts = highlightSegments('Image Resize / Resample', 'resize image');
  assert.deepEqual(marked(parts), ['Image', 'Resize']);
  assert.equal(joined(parts), 'Image Resize / Resample');
});

test('a word start beats a match inside another word', () => {
  // "ip" is the start of "IP", not the "ip" inside "Clipboard".
  assert.deepEqual(marked(highlightSegments('Clipboard IP lookup', 'ip')), ['IP']);
  // With no word start, a match inside a word is still shown.
  assert.deepEqual(marked(highlightSegments('Clipboard', 'ip')), ['ip']);
});

test('overlapping and adjacent matches merge into one mark', () => {
  assert.deepEqual(marked(highlightSegments('Color picker', 'col colo')), ['Colo']);
});

test('nothing typed or nothing found leaves one plain segment', () => {
  assert.deepEqual(highlightSegments('Merge PDFs', ''), [{ text: 'Merge PDFs', match: false }]);
  assert.deepEqual(highlightSegments('Merge PDFs', 'zzz'), [{ text: 'Merge PDFs', match: false }]);
  assert.deepEqual(highlightSegments('', 'pdf'), []);
});

test('punctuation in the query is ignored like the search ignores it', () => {
  assert.deepEqual(marked(highlightSegments('Base64 Encode / Decode', 'base64: decode')), ['Base64', 'Decode']);
});
