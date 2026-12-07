// The DataStore: loaded before plugins, written by the core's writer, a
// flush that tells whether the file holds the latest, and what outlives a
// reload. Runs last: it reloads the page.

import assert from 'node:assert/strict';
import { mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { clientLines, count } from '../log.js';
import { Page, pause } from '../page.js';
import { readDatastore } from '../root.js';

let page: Page;
before(async () => {
  page = await Page.connect(env.port);
});
after(() => page.close());

const value = `v-${Date.now()}`;
const isDebugBuild = () => clientLines(env.log).some((line) => line.level === 'DBG');
const flush = () => page.run(() => window.DataStore.flush().then(() => 'resolved', (error: Error) => `rejected: ${error.message}`));

test("the page holds the file's keys and values", async () => {
  const file = readDatastore(env.root);
  const held = await page.run(
    (keys) => Object.fromEntries(keys.map((key) => [key, window.DataStore.get(key)])),
    Object.keys(file),
  );
  assert.deepEqual(held, file);
});

test("a plugin's init sees the stored values", async () => {
  const seen = await page.run(() => (window as any).__penguLive?.datastore);
  assert.equal(seen?.seed, 'seeded');
  // Not set before the run: JSON carries no undefined, so it comes back absent.
  assert.equal(seen?.check, undefined);
});

test('51 sets and a flush: the file holds the last, written once', async (t) => {
  const before = count(env.log, 'datastore: written');
  const flushed = await page.run(async (value) => {
    for (let i = 0; i < 50; i++) window.DataStore.set('pengu-live-burst', i);
    window.DataStore.set('pengu-live-check', value);
    await window.DataStore.flush();
    return true;
  }, value);
  assert.equal(flushed, true);
  const file = readDatastore(env.root);
  assert.equal(file['pengu-live-burst'], 49);
  assert.equal(file['pengu-live-check'], value);
  // Each write's line is a debug line, compiled out of a release build.
  if (!isDebugBuild()) return t.skip('a release build does not log its writes');
  await pause(300);
  assert.equal(count(env.log, 'datastore: written') - before, 1);
});

test('a write that fails rejects the flush, and the next one resolves', async () => {
  // A folder where the writer stages the file.
  const staged = join(env.root, 'datastore.tmp');
  const before = count(env.log, 'datastore: not written');
  mkdirSync(staged);
  let failed: string;
  try {
    failed = await flush();
  } finally {
    rmSync(staged, { recursive: true });
  }
  assert.equal(failed, 'rejected: the datastore is not written');
  await pause(300);
  assert.equal(count(env.log, 'datastore: not written') - before, 1);
  assert.equal(await flush(), 'resolved');
});

test("after a reload, a plugin's init sees the value set before it", async () => {
  page.run(() => window.reloadClient()).catch(() => {});
  await pause(1000);
  page.close();
  let seen: { check?: string } | undefined;
  for (let tries = 0; tries < 60 && seen === undefined; tries++) {
    await pause(1000);
    try {
      page = await Page.connect(env.port);
      seen = await page.run(() => (window as any).__penguLive?.datastore);
      if (seen === undefined) page.close();
    } catch {
      seen = undefined;
    }
  }
  assert.ok(seen, 'the page did not come back');
  assert.equal(seen.check, value);
  assert.equal(await page.run(() => window.DataStore.get('pengu-live-check')), value);
});

test("the run's keys are removed, through the page", async () => {
  await page.run(async () => {
    for (const key of ['pengu-live-seed', 'pengu-live-check', 'pengu-live-burst']) window.DataStore.remove(key);
    await window.DataStore.flush();
  });
  const left = Object.keys(readDatastore(env.root)).filter((key) => key.startsWith('pengu-live-'));
  assert.deepEqual(left, []);
});
