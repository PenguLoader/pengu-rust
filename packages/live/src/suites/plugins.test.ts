// Plugin discovery and loading, through the fixtures: a folder plugin, one in
// an author's folder, a top-level one, one disabled through the config, and
// one hidden by its name.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { Page } from '../page.js';

let page: Page;
before(async () => {
  page = await Page.connect(env.port);
});
after(() => page.close());

/** What the fixtures recorded in the page. */
const record = () => page.run(() => (window as any).__penguLive ?? {});

test('Pengu.plugins lists each layout, without the disabled or the hidden one', async () => {
  const plugins: string[] = await page.run(() => [...window.Pengu.plugins]);
  for (const entry of ['pengu-live-folder\\index.js', '@pengu-live\\author\\index.js', 'pengu-live-top.js']) {
    assert.ok(plugins.includes(entry), `${entry} is not listed`);
  }
  assert.ok(!plugins.includes('pengu-live-disabled.js'), 'the disabled plugin is listed');
  assert.ok(!plugins.some((entry) => entry.includes('_pengu-live-hidden')), 'the hidden plugin is listed');
});

test("each plugin's init ran with the preload's rcp, and its load after", async () => {
  const { folder, author, top } = await record();
  // The loader names a plugin by the entry's text before its first '/', and
  // the core's entries use '\': so no plugin is given meta here.
  assert.deepEqual(folder, { init: true, meta: null, rcp: 'object', load: true });
  assert.deepEqual(author, { init: true, meta: null, load: true });
  assert.deepEqual(top, { init: true, meta: null, load: true });
});

test('neither the disabled nor the hidden plugin ran', async () => {
  const { disabled, hidden } = await record();
  assert.equal(disabled, undefined);
  assert.equal(hidden, undefined);
});

test('openPluginsFolder shows a folder inside, and refuses one outside', async (t) => {
  if (!env.shell) return t.skip('opens Explorer windows: run with --shell');
  assert.equal(await page.run(() => window.openPluginsFolder('pengu-live-folder') as unknown), true);
  assert.equal(await page.run(() => window.openPluginsFolder('C:\\Windows') as unknown), false);
});
