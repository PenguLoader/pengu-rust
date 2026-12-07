// The options off that are on by default, and no_logging on: Chromium's
// window stays in CEF's, DWM draws no frame, effects are ignored, and the
// client's debug.log is not written.

import assert from 'node:assert/strict';
import { statSync } from 'node:fs';
import { join } from 'node:path';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { Page, pause } from '../page.js';
import { clientFolder, inspectWindow } from '../win32.js';

let page: Page;
before(async () => {
  page = await Page.connect(env.port);
});
after(() => page.close());

test("no transparency: Chromium's window stays in CEF's, which stays visible", () => {
  const window = inspectWindow();
  assert.ok(window.client, "the client's window is not found");
  assert.equal(window.chromiumIsChild, false);
  assert.equal(window.cefWindowVisible, true);
});

test('no decorations: DWM draws no frame, and the frame stays dark', () => {
  const window = inspectWindow();
  assert.equal(window.ncrendering, 0);
  assert.equal(window.dark, 1);
});

test('the page is told, and its effects are ignored', async () => {
  assert.equal(await page.run(() => window.Pengu.useTransparency), false);
  await page.run(() => window.Effect.apply('acrylic', { color: '#0004' }));
  await pause(300);
  assert.equal(inspectWindow().backdrop, 0);
});

test("no_logging: the client's debug.log is not written", () => {
  // The client replaces debug.log at each start: with logging off, the old
  // one is gone and no new one is written.
  const log = statSync(join(clientFolder(), 'debug.log'), { throwIfNoEntry: false });
  assert.ok(!log || log.mtimeMs < env.started, 'written since the run started');
});
