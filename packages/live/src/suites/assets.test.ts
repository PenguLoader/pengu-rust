// https://plugins/: imports as a plugin makes them, the headers on the wire,
// the paths refused, and byte ranges, through the assets and ranges fixtures.

import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';

import { env } from '../env.js';
import { RANGE_LENGTH } from '../fixtures.js';
import { Page, pause } from '../page.js';

const BASE = 'https://plugins';
const ASSETS = `${BASE}/pengu-live-assets`;

interface Response {
  status: number;
  headers: Record<string, string>;
}

let page: Page;
/** Responses and failures seen on the wire, by URL as Chromium writes it. */
const responses = new Map<string, Response>();
const failures = new Map<string, string>();
const requests = new Map<string, string>();

before(async () => {
  page = await Page.connect(env.port);
  page.on('Network.requestWillBeSent', (params) => requests.set(params.requestId, params.request.url));
  page.on('Network.responseReceived', (params) => responses.set(params.response.url, params.response));
  page.on('Network.loadingFailed', (params) => {
    const url = requests.get(params.requestId);
    if (url) failures.set(url, params.errorText);
  });
  await page.send('Network.enable');
});
after(() => page.close());

const header = (response: Response | undefined, name: string) => {
  const key = Object.keys(response?.headers ?? {}).find((key) => key.toLowerCase() === name.toLowerCase());
  return key === undefined ? null : response!.headers[key];
};

/** Fetch `url` in the page: what the page saw, and what crossed the wire. */
async function fetched(url: string, range?: string) {
  const seen = await page
    .run(
      async (url, range) => {
        const response = await fetch(url, range === null ? {} : { headers: { Range: range } });
        const body = new Uint8Array(await response.arrayBuffer());
        return { status: response.status, length: body.length, first: body[0] ?? null, last: body.at(-1) ?? null };
      },
      url,
      range ?? null,
    )
    .catch((error: Error) => ({ error: error.message }));
  await pause(150);
  // Chromium writes the URL in its canonical form: `%2e%2e` as `..`.
  const canonical = new URL(url).href;
  return { seen, wire: responses.get(canonical), failure: failures.get(canonical) };
}

const imports: [string, string, unknown][] = [
  ['index.js', `${ASSETS}/index.js`, 'module ok'],
  ['a folder by its bare name', ASSETS, 'module ok'],
];

for (const [what, url, expected] of imports) {
  test(`import ${what}`, async () => {
    assert.equal(await page.run(async (url) => (await import(url)).default, url), expected);
  });
}

test('import data.json, and with ?raw its text', async () => {
  assert.equal(await page.run(async (url) => (await import(url)).default.ok, `${ASSETS}/data.json`), true);
  assert.equal(
    await page.run(async (url) => (await import(url)).default.trim(), `${ASSETS}/data.json?raw`),
    '{ "ok": true }',
  );
});

test("import an image or ?url: the file's URL", async () => {
  assert.equal(await page.run(async (url) => (await import(url)).default, `${ASSETS}/image.png`), `${ASSETS}/image.png`);
  assert.equal(
    await page.run(async (url) => (await import(url)).default, `${ASSETS}/style.css?url`),
    `${ASSETS}/style.css`,
  );
});

test('import a stylesheet: it applies', async () => {
  const value = await page.run(async (url) => {
    await import(`${url}?run=${Date.now()}`);
    for (let tries = 0; tries < 40; tries++) {
      const value = getComputedStyle(document.documentElement).getPropertyValue('--pengu-live-assets').trim();
      if (value) {
        document.querySelectorAll(`link[href="${url}"]`).forEach((link) => link.remove());
        return value;
      }
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    return null;
  }, `${ASSETS}/style.css`);
  assert.equal(value, '1');
});

test('the image decodes', async () => {
  const width = await page.run(
    (url) =>
      new Promise((resolve) => {
        const image = new Image();
        image.onload = () => resolve(image.naturalWidth);
        image.onerror = () => resolve('error');
        image.src = url;
      }),
    `${ASSETS}/image.png?decode`,
  );
  assert.equal(width, 1);
});

const served: [string, string, Record<string, string | null | RegExp>][] = [
  ['an image: its type, cached, with an ETag', `${ASSETS}/image.png?c=1`, {
    'Content-Type': 'image/png',
    'Cache-Control': 'max-age=31536000, immutable',
    ETag: /^"[0-9a-f]{8}"$/,
  }],
  ['a script: its type, not stored, no ETag', `${ASSETS}/index.js?c=2`, {
    'Content-Type': 'text/javascript',
    'Cache-Control': 'no-store',
    ETag: null,
  }],
  ['a trailing slash: the folder\'s index.js', `${ASSETS}/?c=3`, { 'Content-Type': 'text/javascript' }],
];

for (const [what, url, expected] of served) {
  test(`serves ${what}`, async () => {
    const { seen, wire, failure } = await fetched(url);
    assert.ok(wire, failure ?? 'no response seen');
    assert.equal((seen as { status: number }).status, 200);
    for (const [name, value] of Object.entries({
      ...expected,
      'Access-Control-Allow-Origin': '*',
      'Accept-Ranges': 'bytes',
    })) {
      if (value !== null && typeof value === 'object') assert.match(header(wire, name) ?? '', value, name);
      else assert.equal(header(wire, name), value, name);
    }
  });
}

const refused: [string, string][] = [
  ['a missing file', `${ASSETS}/missing.png?c=4`],
  ['%2e%2e out of the folder', `${BASE}/%2e%2e/config?c=5`],
  ['escaped slashes, which stay escaped', `${ASSETS}/..%2f..%2fconfig?c=6`],
  ['an escaped backslash, which stays escaped', `${BASE}/..%5cconfig?c=7`],
  ['a device name', `${BASE}/con?c=8`],
  ['a device name with an extension', `${ASSETS}/nul.js?c=9`],
];

for (const [what, url] of refused) {
  test(`refuses ${what}: not found`, async () => {
    const { seen, failure } = await fetched(url);
    assert.ok('error' in seen, `fetched, status ${(seen as { status: number }).status}`);
    assert.match(failure ?? '', /ERR_FILE_NOT_FOUND/);
  });
}

/** Byte `i` of the ranges fixture. */
const at = (i: number) => i % 256;
const total = RANGE_LENGTH;

const ranges: { range: string | null; status?: number; contentRange?: string; length?: number; rejected?: true }[] = [
  { range: 'bytes=0-99', status: 206, contentRange: `bytes 0-99/${total}`, length: 100 },
  { range: 'bytes=0-0', status: 206, contentRange: `bytes 0-0/${total}`, length: 1 },
  { range: 'bytes=500-', status: 206, contentRange: `bytes 500-999/${total}`, length: 500 },
  { range: 'bytes=999-999', status: 206, contentRange: `bytes 999-999/${total}`, length: 1 },
  { range: 'bytes=-500', status: 206, contentRange: `bytes 500-999/${total}`, length: 500 },
  { range: 'bytes=-2000', status: 206, contentRange: `bytes 0-999/${total}`, length: total },
  { range: 'bytes=500-99999', status: 206, contentRange: `bytes 500-999/${total}`, length: 500 },
  { range: 'BYTES=0-9', status: 206, contentRange: `bytes 0-9/${total}`, length: 10 },
  { range: 'bytes= 0 - 99 ', status: 206, contentRange: `bytes 0-99/${total}`, length: 100 },
  { range: 'bytes=1000-', status: 416, contentRange: `bytes */${total}`, length: 0 },
  { range: 'bytes=5000-6000', status: 416, contentRange: `bytes */${total}`, length: 0 },
  { range: 'bytes=0-99,200-299', status: 200, length: total },
  { range: null, status: 200, length: total },
  // Chromium refuses these before the request is made.
  { range: 'ab', rejected: true },
  { range: 'bytes=', rejected: true },
  { range: 'items=0-99', rejected: true },
  { range: 'bytes=99-0', rejected: true },
  { range: 'bytes=-0', rejected: true },
];

ranges.forEach((c, index) => {
  test(`range ${c.range === null ? '(none)' : JSON.stringify(c.range)}`, async () => {
    const { seen, wire, failure } = await fetched(`${BASE}/pengu-live-ranges/data.bin?r=${index}`, c.range ?? undefined);
    if (c.rejected) {
      assert.ok('error' in seen, 'Chromium made the request');
      assert.match(failure ?? '', /RANGE_NOT_SATISFIABLE/);
      return;
    }
    assert.ok(!('error' in seen), failure);
    const body = seen as { status: number; length: number; first: number | null; last: number | null };
    assert.equal(body.status, c.status);
    assert.equal(body.length, c.length);
    assert.equal(header(wire, 'Accept-Ranges'), 'bytes');
    if (c.contentRange) assert.equal(header(wire, 'Content-Range'), c.contentRange);
    if (c.status === 206) {
      const [start, end] = c.contentRange!.match(/bytes (\d+)-(\d+)/)!.slice(1).map(Number);
      assert.equal(body.first, at(start));
      assert.equal(body.last, at(end));
      // Where it is sent, it is the body's, but for an end past the file's,
      // which CEF writes as asked.
      const length = header(wire, 'Content-Length');
      if (length !== null && c.range !== 'bytes=500-99999') assert.equal(Number(length), body.length);
    }
  });
});
