// The globals on the main page's `window`, against what @pengujs/types
// declares. Each list is keyed on a declared type, so a member added to the
// types, or taken from them, fails the build until it is listed here.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import type {
  CommandBar,
  DataStore,
  Effect,
  OsGlobal,
  PenguGlobal,
  PenguWindow,
  Toast,
} from '@pengujs/types';

import { env } from '../env.js';
import { Page } from '../page.js';

type Kind = 'object' | 'function' | 'string' | 'boolean';

const WINDOW: Record<keyof PenguWindow, Kind> = {
  Pengu: 'object',
  os: 'object',
  DataStore: 'object',
  CommandBar: 'object',
  Toast: 'object',
  Effect: 'object',
  openDevTools: 'function',
  openPluginsFolder: 'function',
  reloadClient: 'function',
  restartClient: 'function',
  getScriptPath: 'function',
};

const PENGU: Record<keyof PenguGlobal, Kind> = {
  version: 'string',
  superPotato: 'boolean',
  useTransparency: 'boolean',
  plugins: 'object',
  isMac: 'boolean',
};

const OS: Record<keyof OsGlobal, Kind> = { name: 'string', version: 'string', build: 'string' };

const METHODS: Record<string, Record<string, 'function'>> = {
  DataStore: { has: 'function', get: 'function', set: 'function', remove: 'function', flush: 'function' } satisfies Record<
    keyof DataStore,
    'function'
  >,
  Effect: { apply: 'function', clear: 'function', setTheme: 'function' } satisfies Record<keyof Effect, 'function'>,
  Toast: { success: 'function', error: 'function', promise: 'function' } satisfies Record<keyof Toast, 'function'>,
  CommandBar: { addAction: 'function', show: 'function', update: 'function' } satisfies Record<
    keyof CommandBar,
    'function'
  >,
};

let page: Page;
before(async () => {
  page = await Page.connect(env.port);
});
after(() => page.close());

/** What `typeof` gives in the page for each key of `object`, the global named `path`. */
const kinds = (path: string, keys: string[]) =>
  page.run(
    (path, keys) => {
      const object: any = path ? (window as any)[path] : window;
      return Object.fromEntries(keys.map((key) => [key, typeof object?.[key]]));
    },
    path,
    keys,
  );

test('every global the types declare is on window, of its kind', async () => {
  assert.deepEqual(await kinds('', Object.keys(WINDOW)), WINDOW);
});

test("window.Pengu's and window.os's fields are the declared kinds", async () => {
  assert.deepEqual(await kinds('Pengu', Object.keys(PENGU)), PENGU);
  assert.deepEqual(await kinds('os', Object.keys(OS)), OS);
});

test('each API object has the declared methods', async () => {
  for (const [name, methods] of Object.entries(METHODS)) {
    assert.deepEqual(await kinds(name, Object.keys(methods)), methods, name);
  }
});

test("window.Pengu is as the core and the preload left it", async () => {
  const pengu = await page.run(() => ({
    version: window.Pengu.version,
    superPotato: window.Pengu.superPotato,
    useTransparency: window.Pengu.useTransparency,
    isMac: window.Pengu.isMac,
    plugins: Array.isArray(window.Pengu.plugins),
    frozen: Object.isFrozen(window.Pengu),
    disabledPlugins: 'disabledPlugins' in window.Pengu,
  }));
  assert.match(pengu.version, /^\d+\.\d+\.\d+/);
  assert.deepEqual(
    { ...pengu, version: undefined },
    {
      version: undefined,
      superPotato: false,
      useTransparency: true,
      isMac: false,
      plugins: true,
      frozen: true,
      disabledPlugins: false,
    },
  );
});

test("window.os is Windows', its build the end of its version", async () => {
  const os = await page.run(() => ({ ...window.os }));
  assert.equal(os.name, 'win');
  assert.match(os.version, /^10\.0\.\d+$/);
  assert.ok(os.version.endsWith(`.${os.build}`), `version ${os.version}, build ${os.build}`);
});

test('the preload took window.__native', async () => {
  assert.equal(await page.run(() => '__native' in window), false);
});
