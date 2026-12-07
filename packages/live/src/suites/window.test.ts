// The client's window, read through Win32: as the core set it up, the
// effects and theme the page asks for, and DevTools.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { closeTarget, isDevTools, Page, pause, targets } from '../page.js';
import { inspectWindow } from '../win32.js';

/** The backdrops the core records on the window, by effect. */
const BACKDROP = { none: 0, acrylic: 3, mica: 5 };

let page: Page;
let build = 0;
before(async () => {
  page = await Page.connect(env.port);
  build = Number(await page.run(() => window.os.build));
});
after(async () => {
  // Leave no DevTools window behind.
  for (const target of (await targets(env.port)).filter(isDevTools)) await closeTarget(env.port, target.id);
  page.close();
});

/** The window, `ms` after the page's last call. */
async function settled(ms = 300) {
  await pause(ms);
  return inspectWindow();
}

test('the window is set up: Chromium moved up, a dark frame, DWM drawing it', () => {
  const window = inspectWindow();
  assert.ok(window.client, "the client's window is not found");
  assert.equal(window.chromiumIsChild, true);
  assert.equal(window.cefWindowVisible, false);
  assert.equal(window.dark, 1);
  assert.equal(window.ncrendering, 1);
});

test('Effect.apply sets a backdrop, another replaces it, and Effect.clear takes it away', async (t) => {
  if (build < 22523) return t.skip(`Windows build ${build} has no system backdrops`);
  await page.run(() => window.Effect.apply('acrylic', { color: '#0004' }));
  assert.equal((await settled()).backdrop, BACKDROP.acrylic);
  await page.run(() => window.Effect.apply('mica'));
  assert.equal((await settled()).backdrop, BACKDROP.mica);
  await page.run(() => window.Effect.clear());
  assert.equal((await settled()).backdrop, BACKDROP.none);
});

test('Effect.setTheme: the window ends dark after light, then dark', async () => {
  // The preload sends dark for 'light' too (`else (theme === 'dark')` is a
  // statement of its own), so only the last call can be told apart.
  await page.run(() => window.Effect.setTheme('light'));
  await settled();
  await page.run(() => window.Effect.setTheme('dark'));
  assert.equal((await settled()).dark, 1);
});

test('openDevTools opens one window, and a second call opens no other', async () => {
  await page.run(() => window.openDevTools());
  const opened = await settled(2500);
  await page.run(() => window.openDevTools());
  const again = await settled(800);
  assert.equal(opened.devtools.length, 1, 'no DevTools window');
  assert.equal(again.devtools.length, 1);
});

test("DevTools' title shows no password", () => {
  const { devtools } = inspectWindow();
  assert.ok(devtools.length > 0, 'no DevTools window');
  // A title that holds userinfo is never printed, not even masked.
  const leaking = devtools.filter((window) => window.userinfo).length;
  assert.equal(leaking, 0, `${leaking} DevTools title(s) hold userinfo`);
});
