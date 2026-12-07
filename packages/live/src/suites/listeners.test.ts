// Listeners for `load` and `DOMContentLoaded` added after the page fired
// them, as a plugin that imports slowly adds them: each still runs, once.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { Page } from '../page.js';

let page: Page;
before(async () => {
  page = await Page.connect(env.port);
});
after(() => page.close());

/** What a listener added now to `target` for `type` is called with, within a second. */
const late = (target: 'window' | 'document', type: string) =>
  page.run(
    (target, type) =>
      new Promise((resolve) => {
        const on: EventTarget = target === 'window' ? window : document;
        on.addEventListener(type, function (this: unknown, event: Event) {
          resolve({ type: event.type, self: this === on });
        });
        setTimeout(() => resolve('not called'), 1000);
      }),
    target,
    type,
  );

test("a late listener for window's load runs, with a load event", async () => {
  assert.deepEqual(await late('window', 'load'), { type: 'load', self: true });
});

test('a late listener for DOMContentLoaded runs, on window and on document', async () => {
  assert.deepEqual(await late('window', 'DOMContentLoaded'), { type: 'DOMContentLoaded', self: true });
  assert.deepEqual(await late('document', 'DOMContentLoaded'), { type: 'DOMContentLoaded', self: true });
});

test('a late listener object has its handleEvent called', async () => {
  const called = await page.run(
    () =>
      new Promise((resolve) => {
        window.addEventListener('load', { handleEvent: (event: Event) => resolve(event.type) });
        setTimeout(() => resolve('not called'), 1000);
      }),
  );
  assert.equal(called, 'load');
});

test('a late listener whose signal is aborted does not run', async () => {
  const called = await page.run(
    () =>
      new Promise((resolve) => {
        const controller = new AbortController();
        window.addEventListener('load', () => resolve('called'), { signal: controller.signal });
        controller.abort();
        setTimeout(() => resolve('not called'), 300);
      }),
  );
  assert.equal(called, 'not called');
});

test('other events still reach their listeners, and a null listener is ignored', async () => {
  const result = await page.run(() => {
    let heard = 0;
    window.addEventListener('pengu-live-event', () => heard++);
    window.dispatchEvent(new Event('pengu-live-event'));
    (window as EventTarget).addEventListener('load', null);
    return heard;
  });
  assert.equal(result, 1);
});
