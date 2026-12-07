// Runs the live checks against the client. For a group of suites it writes
// the config they need and puts the fixtures in the plugins folder, waits
// for the client the user starts, runs each suite with node:test, then puts
// the config back and removes the fixtures.
//
//   node dist/run.js [group] [--shell]
//
// A group is one start of the client, since the core reads the config once.
// --shell lets the checks that open Explorer windows run.

import { spawn } from 'node:child_process';
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { disabledHash, place, remove } from './fixtures.js';
import { listen } from './log.js';
import { Page, pause } from './page.js';
import { configPath, dataRoot, pluginsPath, readDatastore, writeDatastore } from './root.js';
import { clientRuns } from './win32.js';

const PORT = 8888;

interface Group {
  about: string;
  config: Record<string, string>;
  /** The fixture set put in the plugins folder, from `fixtures/`. */
  fixtures: string | null;
  /** Whether the datastore is given the key the datastore suite expects. */
  seed: boolean;
  suites: string[];
}

const GROUPS: Record<string, Group> = {
  default: {
    about: 'the options at their defaults, but DevTools, on for the window suite to open it',
    config: { use_devtools: 'true', disabled_plugins: disabledHash('pengu-live-disabled.js') },
    fixtures: 'default',
    seed: true,
    // The loader suite waits out the plugins' timeout, so it runs late; the
    // datastore suite reloads the page, so it runs last.
    suites: ['boot', 'globals', 'plugins', 'rcp', 'listeners', 'assets', 'window', 'loader', 'datastore'],
  },
  'options-off': {
    about: 'no_logging on, use_transparency and use_decorations off',
    config: { no_logging: 'true', use_transparency: 'false', use_decorations: 'false' },
    fixtures: null,
    seed: false,
    suites: ['options-off'],
  },
  'slow-plugin': {
    about: 'a plugin whose init never ends, which the client must not wait for',
    config: {},
    fixtures: 'slow-plugin',
    seed: false,
    suites: ['slow-plugin'],
  },
};

/** What a run changed, kept on disk so that one that did not finish is undone by the next. */
interface State {
  root: string;
  /** The config as it was: null where there was none. */
  config: string | null;
  placed: string[];
  /** Whether the datastore was given the run's seed. */
  seeded: boolean;
}

const STATE = join(tmpdir(), 'pengu-live-state.json');

function save(state: State): void {
  writeFileSync(STATE, JSON.stringify(state));
}

function undo(state: State): void {
  if (state.config === null) rmSync(configPath(state.root), { force: true });
  else writeFileSync(configPath(state.root), state.config);
  remove(pluginsPath(state.root), state.placed);
  // A running client holds its own copy of the datastore, which it writes
  // back: its keys are removed through the page, by the datastore suite.
  if (state.seeded && !clientRuns()) unseed(state.root);
  rmSync(STATE, { force: true });
}

/** Remove the run's keys from the datastore, with the client closed. */
function unseed(root: string): Record<string, unknown> {
  const data = readDatastore(root);
  const keys = Object.keys(data).filter((key) => key.startsWith('pengu-live-'));
  for (const key of keys) delete data[key];
  if (keys.length) writeDatastore(root, data);
  return data;
}

/** Wait for the client's main page to be loaded, with the preload run. */
async function waitForClient(timeout: number): Promise<void> {
  const until = Date.now() + timeout;
  while (Date.now() < until) {
    await pause(1000);
    let page: Page | undefined;
    try {
      page = await Page.connect(PORT);
      const ready = await page.run(
        () => document.readyState === 'complete' && typeof window.Pengu?.version === 'string',
      );
      if (ready) {
        // Plugins' load listeners run once the page has loaded.
        await pause(2000);
        return;
      }
    } catch {
      // Not up yet.
    } finally {
      page?.close();
    }
  }
  throw new Error('the client did not come up');
}

/** Wait for the client to be closed, which a run's config needs. */
async function waitForClose(timeout: number): Promise<void> {
  if (!clientRuns()) return;
  console.log('Close League: the core reads the config only when the client starts. Waiting for it to close...');
  const until = Date.now() + timeout;
  while (clientRuns()) {
    if (Date.now() > until) throw new Error('the client was not closed');
    await pause(1000);
  }
}

function runSuite(file: string, env: NodeJS.ProcessEnv): Promise<number> {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, ['--test', '--test-reporter=spec', file], { stdio: 'inherit', env });
    child.on('exit', (code) => resolve(code ?? 1));
  });
}

async function main(): Promise<number> {
  const args = process.argv.slice(2);
  const name = args.find((arg) => !arg.startsWith('--')) ?? 'default';
  const group = GROUPS[name];
  if (!group) {
    console.error(`usage: node dist/run.js [${Object.keys(GROUPS).join(' | ')}] [--shell]`);
    return 2;
  }

  await waitForClose(30 * 60_000);
  if (existsSync(STATE)) {
    undo(JSON.parse(readFileSync(STATE, 'utf8')) as State);
    console.log('A run did not finish: its config is put back and its fixtures removed.');
  }

  const root = dataRoot();
  const config = configPath(root);
  const state: State = {
    root,
    config: existsSync(config) ? readFileSync(config, 'utf8') : null,
    placed: [],
    seeded: false,
  };
  save(state);
  const log = join(tmpdir(), `pengu-live-${Date.now()}.log`);
  const listener = listen(log);
  // Ctrl+C ends the suite running; the run then puts everything back.
  process.on('SIGINT', () => {});
  try {
    const options = { debug_port: String(PORT), ...group.config };
    writeFileSync(config, Object.entries(options).map(([key, value]) => `${key} = ${value}\n`).join(''));
    if (group.fixtures) {
      state.placed = place(pluginsPath(root), group.fixtures);
      save(state);
    }
    if (group.seed) {
      // A key the datastore suite expects a plugin's init to see. The client
      // is closed, so the file is the only copy.
      state.seeded = true;
      save(state);
      writeDatastore(root, { ...unseed(root), 'pengu-live-seed': 'seeded' });
    }

    const started = Date.now();
    console.log(`Group "${name}": ${group.about}.`);
    console.log('Start League now. Waiting for the client...');
    await waitForClient(30 * 60_000);

    const env = {
      ...process.env,
      PENGU_LIVE_PORT: String(PORT),
      PENGU_LIVE_ROOT: root,
      PENGU_LIVE_LOG: log,
      PENGU_LIVE_STARTED: String(started),
      PENGU_LIVE_SHELL: args.includes('--shell') ? '1' : '',
    };
    const failed: string[] = [];
    for (const suite of group.suites) {
      const file = fileURLToPath(new URL(`./suites/${suite}.test.js`, import.meta.url));
      if ((await runSuite(file, env)) !== 0) failed.push(suite);
    }
    console.log(failed.length ? `FAILED: ${failed.join(', ')}` : `All ${group.suites.length} suites passed.`);
    return failed.length ? 1 : 0;
  } finally {
    listener.kill();
    undo(state);
    console.log('The config is put back and the fixtures removed. The client keeps the run\'s options until it restarts.');
    console.log(`The core's log for the run: ${log}`);
  }
}

main().then(
  (code) => process.exit(code),
  (error: Error) => {
    console.error(error.message);
    process.exit(1);
  },
);
