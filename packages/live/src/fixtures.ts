// The plugins a run puts in the plugins folder: a set from `fixtures/`, one
// per group, and for the default set two binary files made here. Every name
// starts with `pengu-live` (or is `@pengu-live`, `_pengu-live-hidden.js`),
// and none may be there already.

import { cpSync, existsSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { deflateSync } from 'node:zlib';

const FIXTURES = fileURLToPath(new URL('../fixtures', import.meta.url));

/** The range fixture's length; its byte `i` is `i % 256`. */
export const RANGE_LENGTH = 1000;

/** The files made here for `set`, by path inside the plugins folder. */
function made(set: string): [string, Buffer][] {
  if (set !== 'default') return [];
  const ranges = Buffer.alloc(RANGE_LENGTH);
  for (let i = 0; i < ranges.length; i++) ranges[i] = i % 256;
  return [
    [join('pengu-live-assets', 'image.png'), png()],
    [join('pengu-live-ranges', 'data.bin'), ranges],
  ];
}

/** The top-level names `set` puts in the plugins folder. */
export function names(set: string): string[] {
  const madeNames = made(set).map(([path]) => path.split(/[\\/]/)[0]);
  return [...new Set([...readdirSync(join(FIXTURES, set)), ...madeNames])].sort();
}

/**
 * Put the fixtures of `set` in `plugins`. Refuses, putting nothing, where
 * any of their names is taken. The names put, to remove after.
 */
export function place(plugins: string, set: string): string[] {
  const taken = names(set).filter((name) => existsSync(join(plugins, name)));
  if (taken.length) throw new Error(`the plugins folder already holds ${taken.join(', ')}`);
  mkdirSync(plugins, { recursive: true });
  for (const name of readdirSync(join(FIXTURES, set))) {
    cpSync(join(FIXTURES, set, name), join(plugins, name), { recursive: true, errorOnExist: true, force: false });
  }
  for (const [path, data] of made(set)) {
    mkdirSync(join(plugins, path, '..'), { recursive: true });
    writeFileSync(join(plugins, path), data);
  }
  return names(set);
}

/** Remove what `place` put. */
export function remove(plugins: string, placed: string[]): void {
  for (const name of placed) rmSync(join(plugins, name), { recursive: true, force: true });
}

/**
 * The hash the preload gives a plugin's entry, for `disabled_plugins`: as
 * its loader computes it, over the lowercased entry with forward slashes.
 */
export function disabledHash(entry: string): string {
  const data = new TextEncoder().encode(entry.toLowerCase().replace(/\\/g, '/'));
  let hash = 0x811c9dc5;
  for (const byte of data) {
    hash ^= byte;
    hash += (hash << 1) + (hash << 4) + (hash << 7) + (hash << 8) + (hash << 24);
  }
  return (hash >>> 0).toString(16);
}

/** A 1x1 PNG, one opaque white pixel. */
function png(): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type, 'latin1'), data]);
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(body));
    return Buffer.concat([length, body, crc]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(1, 0); // width
  header.writeUInt32BE(1, 4); // height
  header[8] = 8; // bit depth
  header[9] = 2; // truecolour
  const pixels = deflateSync(Buffer.from([0, 255, 255, 255])); // filter none, RGB
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', pixels),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

function crc32(data: Buffer): number {
  let crc = 0xffffffff;
  for (const byte of data) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = crc & 1 ? (crc >>> 1) ^ 0xedb88320 : crc >>> 1;
  }
  return (crc ^ 0xffffffff) >>> 0;
}
