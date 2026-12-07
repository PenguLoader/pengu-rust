// The hooks on the client's own plugins (RCP), as a plugin and the page see
// them, and the socket a plugin is given.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { Page } from '../page.js';

let page: Page;
before(async () => {
  page = await Page.connect(env.port);
});
after(() => page.close());

/** What the RCP fixture recorded in the page. */
const record = () => page.run(() => (window as any).__penguLive?.rcp);

test('window.rcp holds the hooks and the graph, and cannot be replaced', async () => {
  const rcp = await page.run(() => {
    const descriptor = Object.getOwnPropertyDescriptor(window, 'rcp')!;
    const rcp = (window as any).rcp;
    return {
      writable: descriptor.writable,
      enumerable: descriptor.enumerable,
      configurable: descriptor.configurable,
      kinds: Object.fromEntries(Object.keys(rcp).map((key) => [key, typeof rcp[key]])),
    };
  });
  assert.deepEqual(rcp, {
    writable: false,
    enumerable: false,
    configurable: false,
    kinds: {
      preInit: 'function',
      postInit: 'function',
      whenReady: 'function',
      get: 'function',
      graph: 'function',
      dependencies: 'function',
      dependents: 'function',
      names: 'function',
    },
  });
});

test("the graph lists the client's plugins, and their dependencies", async () => {
  const graph = await page.run(async () => {
    const rcp = (window as any).rcp;
    return {
      names: await rcp.names(),
      dependencies: await rcp.dependencies('rcp-fe-lol-shared-components'),
      dependents: await rcp.dependents('rcp-fe-common-libs'),
    };
  });
  for (const name of ['rcp-fe-common-libs', 'rcp-fe-lol-shared-components']) {
    assert.ok(graph.names.includes(name), `${name} is not in the graph`);
  }
  assert.ok(Array.isArray(graph.dependencies));
  assert.ok(graph.dependents.length > 0, 'nothing depends on rcp-fe-common-libs');
});

test("a plugin's init runs before the client's plugins register", async () => {
  assert.equal((await record())?.commonLibsAtInit, 'undefined');
});

test("a plugin's callbacks run around a client plugin's registration, in order", async () => {
  const { order, provider, api } = await record();
  assert.deepEqual(order, ['preInit', 'postInit', 'whenReady']);
  assert.equal(provider, 'object');
  assert.equal(api, 'object');
});

test('a plugin is found by its name with or without the prefix, in any case', async () => {
  const same = await page.run(() => {
    const rcp = (window as any).rcp;
    const api = rcp.get('rcp-fe-common-libs');
    return typeof api === 'object' && rcp.get('FE-Common-Libs') === api;
  });
  assert.equal(same, true);
});

test('once a plugin is ready, preInit is refused and whenReady gives its API', async () => {
  const late = await page.run(async () => {
    const rcp = (window as any).rcp;
    return {
      preInit: rcp.preInit('rcp-fe-common-libs', () => {}),
      ready: (await rcp.whenReady('rcp-fe-common-libs')) === rcp.get('rcp-fe-common-libs'),
    };
  });
  assert.deepEqual(late, { preInit: false, ready: true });
});

test('a socket listener is taken away by its disconnect, once', async () => {
  assert.deepEqual((await record())?.socket, { observed: 'function', first: true, second: false });
});
