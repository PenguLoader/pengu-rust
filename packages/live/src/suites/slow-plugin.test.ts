// A plugin whose init never ends: the loader warns once its time is up, and
// lets the client's own plugins register without it.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { type ConsoleMessage, Page, pause } from '../page.js';

let page: Page;
let logged: ConsoleMessage[];
before(async () => {
  page = await Page.connect(env.port);
  logged = await page.console();
});
after(() => page.close());

/** Wait for `check` to hold, for up to `ms`. Whether it did. */
async function eventually(check: () => Promise<boolean> | boolean, ms: number): Promise<boolean> {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    if (await check()) return true;
    await pause(500);
  }
  return check();
}

test("the slow plugin's init started, and never ended", async () => {
  assert.equal(await page.run(() => (window as any).__penguLive?.slow), 'started');
  assert.ok(!logged.some((message) => message.text.includes('Loaded plugin "pengu-live-slow.js"')));
});

test('the loader warns once its time is up', async () => {
  const warned = () => logged.some((message) => message.text.includes('plugin load exceeded'));
  assert.ok(await eventually(warned, 30_000), 'no timeout warning');
});

test("the client's plugins register without waiting for it", async () => {
  const ready = () => page.run(() => typeof (window as any).rcp.get('rcp-fe-common-libs') === 'object');
  assert.ok(await eventually(ready, 30_000), 'rcp-fe-common-libs did not register');
});
