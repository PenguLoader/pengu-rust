// The loader's account of the plugins, in the page's console: each one
// loaded, and no timeout warning once every plugin finished in time.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { type ConsoleMessage, Page, pause } from '../page.js';

/** The loader's time limit for the plugins, and a margin past it. */
const TIMEOUT_MS = 15_000;
const MARGIN_MS = 1_000;

let page: Page;
let logged: ConsoleMessage[];
before(async () => {
  page = await Page.connect(env.port);
  logged = await page.console();
});
after(() => page.close());

test('the loader logged each fixture plugin as loaded, and none as failed', () => {
  for (const entry of ['pengu-live-folder\\index.js', '@pengu-live\\author\\index.js', 'pengu-live-top.js']) {
    assert.ok(
      logged.some((message) => message.text.includes(`Loaded plugin "${entry}"`)),
      `${entry} was not logged as loaded`,
    );
  }
  const failed = logged.filter((message) => /Failed to \w+ plugin "[^"]*pengu-live/.test(message.text));
  assert.equal(failed.length, 0, `${failed.length} fixture(s) failed`);
});

test('no timeout warning, once the time limit has passed', async () => {
  // Since the page began: a warning left armed would show by then.
  const since = await page.run(() => performance.now());
  if (since < TIMEOUT_MS + MARGIN_MS) await pause(TIMEOUT_MS + MARGIN_MS - since);
  assert.ok(!logged.some((message) => message.text.includes('plugin load exceeded')), 'a timeout warning');
});
