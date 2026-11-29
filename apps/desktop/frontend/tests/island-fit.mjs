// The Island keeps its size when its window is fitted to it (BR-2). On Hyprland the native window shrinks to the
// card, so the page's viewport is the card's own height: nothing in the card may be sized from the viewport, or each
// fit shrinks the card and the next fit shrinks the window again, down to nothing. Reopening hands the page the full
// canvas while the window may still have its fitted size.
// Run: node tests/island-fit.mjs   (PLAYWRIGHT_CHROMIUM may name a Chromium binary to use.)
import { chromium } from 'playwright';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const port = process.env.FIT_PORT ?? '5233';
const vite = spawn(process.execPath, ['node_modules/vite/bin/vite.js', '--port', port, '--strictPort', '--host', '127.0.0.1'], { cwd: root, stdio: 'ignore' });
const base = `http://127.0.0.1:${port}/tests/visual.html`;
const CANVAS = 740;
const SHADOW_ROOM = 24; // island.rs ISLAND_SHADOW_ROOM
const failures = [];

const cardBottom = (page) => page.locator('.island-shell').evaluate((el) => el.getBoundingClientRect().bottom);

/** Fits the "window" to the card the way island.rs does on Hyprland, a few times; the card must not move. */
async function fitRepeatedly(page, label) {
  await page.waitForTimeout(400);
  const first = await cardBottom(page);
  for (let round = 1; round <= 4; round++) {
    await page.setViewportSize({ width: CANVAS, height: Math.ceil(first) + SHADOW_ROOM });
    await page.waitForTimeout(300);
    const now = await cardBottom(page);
    if (Math.abs(now - first) > 1) {
      failures.push(`${label}: fit ${round} changed the card's bottom from ${first.toFixed(0)} to ${now.toFixed(0)} px`);
      return first;
    }
  }
  // Reopened: the full canvas comes with the event, while the window still has its fitted size. The card's area is
  // sent again even though it didn't change, so the native side fits the window that was set back to the canvas.
  const sent = await page.evaluate(() => window.__arcadeFixture.regions);
  await page.evaluate((canvas) => window.__arcadeFixture.emit('arcade://island-shown', canvas), CANVAS);
  await page.waitForTimeout(300);
  if (await page.evaluate(() => window.__arcadeFixture.regions) <= sent) failures.push(`${label}: reopening didn't send the card's area again, so the window stays at the full canvas`);
  const reopened = await cardBottom(page);
  if (Math.abs(reopened - first) > 1) failures.push(`${label}: reopening changed the card's bottom from ${first.toFixed(0)} to ${reopened.toFixed(0)} px`);
  return first;
}

try {
  for (let i = 0; i < 80; i++) { try { await fetch(base); break; } catch { await new Promise((resolve) => setTimeout(resolve, 250)); } }
  const browser = await chromium.launch(process.env.PLAYWRIGHT_CHROMIUM ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM } : {});
  try {
    // Nothing typed, with suggestions (a copied link, favourites).
    let page = await browser.newPage({ viewport: { width: CANVAS, height: CANVAS } });
    page.on('pageerror', (error) => failures.push(`suggestions: ${error.message}`));
    await page.goto(`${base}?clipboard=${encodeURIComponent('https://www.youtube.com/watch?v=dQw4w9WgXcQ')}&favorites=arcade.convert.units,arcade.convert.currency,arcade.text.case,arcade.image.convert,arcade.pdf.merge`);
    await page.waitForSelector('.island-shell');
    await fitRepeatedly(page, 'Island with suggestions');
    await page.close();

    // A search with many results.
    page = await browser.newPage({ viewport: { width: CANVAS, height: CANVAS } });
    page.on('pageerror', (error) => failures.push(`search: ${error.message}`));
    await page.goto(base);
    await page.waitForSelector('.island-shell');
    await page.keyboard.type('convert');
    await page.waitForSelector('.search-panel');
    const bottom = await fitRepeatedly(page, 'Island search');
    if (bottom < 200) failures.push(`Island search: the card is only ${bottom.toFixed(0)} px tall with results showing`);
    await page.close();
  } finally {
    await browser.close();
  }
} catch (error) {
  failures.push(String(error?.stack ?? error));
} finally {
  vite.kill();
}

if (failures.length) {
  console.error(`Island fit check failed:\n- ${failures.join('\n- ')}`);
  process.exit(1);
}
console.log('Island fit check passed: the card keeps its size when the window is fitted to it and when it reopens.');
