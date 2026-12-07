// The data root: the config, the datastore and the plugins folder.

import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

/** The data root `scripts/activate.ps1` makes: `%LOCALAPPDATA%\.pengu`. */
export function dataRoot(): string {
  const local = process.env.LOCALAPPDATA;
  if (!local) throw new Error('LOCALAPPDATA is not set');
  const root = join(local, '.pengu');
  if (!existsSync(root)) throw new Error(`no data root at ${root}: run scripts/activate.ps1 first`);
  return root;
}

export const configPath = (root: string) => join(root, 'config');
export const datastorePath = (root: string) => join(root, 'datastore');
export const pluginsPath = (root: string) => join(root, 'plugins');

/** The key the datastore's bytes are XORed with. */
const KEY = Buffer.from('A5dgY6lz9fpG9kGNiH1mZ');

function transform(data: Buffer): Buffer {
  for (let i = 0; i < data.length; i++) data[i] ^= KEY[i % KEY.length];
  return data;
}

/** The datastore's object: empty where there is no file. */
export function readDatastore(root: string): Record<string, unknown> {
  const path = datastorePath(root);
  if (!existsSync(path)) return {};
  return JSON.parse(transform(readFileSync(path)).toString('utf8'));
}

/** Write the datastore: only while the client is closed, which keeps its own copy. */
export function writeDatastore(root: string, data: Record<string, unknown>): void {
  writeFileSync(datastorePath(root), transform(Buffer.from(JSON.stringify(data), 'utf8')));
}
