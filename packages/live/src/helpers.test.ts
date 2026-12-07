// The runner's own pieces, which need no client: CI runs these.

import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { disabledHash, names, place, RANGE_LENGTH, remove } from './fixtures.js';
import { clientLines } from './log.js';
import { scrub } from './page.js';

function folder(): string {
  return mkdtempSync(join(tmpdir(), 'pengu-live-test-'));
}

test('the fixtures are placed, and removed, by their names', () => {
  const plugins = folder();
  try {
    writeFileSync(join(plugins, 'mine.js'), '');
    const placed = place(plugins, 'default');
    assert.deepEqual(placed, names('default'));
    assert.ok(existsSync(join(plugins, '@pengu-live', 'author', 'index.js')));
    assert.equal(readFileSync(join(plugins, 'pengu-live-ranges', 'data.bin')).length, RANGE_LENGTH);
    const png = readFileSync(join(plugins, 'pengu-live-assets', 'image.png'));
    assert.deepEqual([...png.subarray(1, 4)], [...Buffer.from('PNG')]);
    remove(plugins, placed);
    assert.deepEqual(readdirSync(plugins), ['mine.js']);
  } finally {
    rmSync(plugins, { recursive: true, force: true });
  }
});

test('nothing is placed where a fixture name is taken', () => {
  const plugins = folder();
  try {
    mkdirSync(join(plugins, 'pengu-live-folder'));
    assert.throws(() => place(plugins, 'default'), /already holds pengu-live-folder/);
    assert.deepEqual(readdirSync(plugins), ['pengu-live-folder']);
  } finally {
    rmSync(plugins, { recursive: true, force: true });
  }
});

test("a disabled plugin's hash is the preload's: lowercased, with forward slashes", () => {
  // As the preload's own getHash gives it for this entry.
  assert.equal(disabledHash('pengu-live-disabled.js'), 'a8674691');
  assert.equal(disabledHash('@Pengu-Live\\Author\\index.js'), disabledHash('@pengu-live/author/index.js'));
});

test('scrub blanks the userinfo in a URL', () => {
  assert.equal(
    scrub('at https://riot:s3cret@127.0.0.1:50000/index.html:1'),
    'at https://***@127.0.0.1:50000/index.html:1',
  );
  assert.equal(scrub('https://plugins/a.js'), 'https://plugins/a.js');
});

test("the log's lines are the client's and its bootstrap's, parsed", () => {
  const dir = folder();
  const file = join(dir, 'log');
  try {
    writeFileSync(
      file,
      [
        'listening since 12:00:00',
        '12:00:01.000  23688 rundll32  [pengu] INFO bootstrap: the client runs, core=true',
        '12:00:01.100  22332 LeagueClientUx  [pengu] INFO core: in the browser, pid=22332',
        '12:00:02.000   1304 LeagueClientUxRender renderer [pengu] DBG  renderer: a plugin',
        '12:00:03.000  17380 pengu_cef-a3b3 [pengu] ERR  a test of our own',
      ].join('\r\n'),
    );
    assert.deepEqual(clientLines(file), [
      { process: 'rundll32', level: 'INFO', message: 'bootstrap: the client runs, core=true' },
      { process: 'LeagueClientUx', level: 'INFO', message: 'core: in the browser, pid=22332' },
      { process: 'LeagueClientUxRender', level: 'DBG', message: 'renderer: a plugin' },
    ]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
