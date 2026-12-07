// The core's own account of the client's start, from its log.

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { env } from '../env.js';
import { clientLines } from '../log.js';

test('the bootstrap started the client with the core', () => {
  const line = clientLines(env.log).find((line) => line.message.startsWith('bootstrap: the client runs'));
  assert.ok(line, 'no bootstrap line');
  assert.match(line.message, /\bcore=true\b/);
});

test('the core set up the browser, the window and the main page', () => {
  const messages = clientLines(env.log).map((line) => line.message);
  for (const start of [
    'core: in the browser',
    'browser: the main browser is marked',
    "window: the client's window is set up",
    'core: in a renderer',
    'renderer: the main page is set up',
  ]) {
    assert.ok(messages.some((message) => message.startsWith(start)), `no line "${start}"`);
  }
});

test("the client's own cache folder is kept", (t) => {
  const lines = clientLines(env.log);
  // A debug line, compiled out of a release build.
  if (!lines.some((line) => line.level === 'DBG')) return t.skip('a release build');
  assert.ok(lines.some((line) => line.message === "browser: the client's own cache folder is kept"));
});

test('the client logged no error', () => {
  const errors = clientLines(env.log).filter((line) => line.level === 'ERR');
  assert.deepEqual(errors.map((line) => line.message), []);
});
