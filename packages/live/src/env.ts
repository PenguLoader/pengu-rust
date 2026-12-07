// What the runner tells a suite about the run, through the environment.

function required(name: string): string {
  const value = process.env[name];
  if (!value) throw new Error(`${name} is not set: run the suites through dist/run.js`);
  return value;
}

export const env = {
  /** The client's debug port. */
  get port() {
    return Number(required('PENGU_LIVE_PORT'));
  },
  /** The data root: the config, the datastore and the plugins folder. */
  get root() {
    return required('PENGU_LIVE_ROOT');
  },
  /** The core's log for the run. */
  get log() {
    return required('PENGU_LIVE_LOG');
  },
  /** When the run started, in ms since the epoch: before the client did. */
  get started() {
    return Number(required('PENGU_LIVE_STARTED'));
  },
  /** Whether checks that open Explorer windows run. */
  get shell() {
    return process.env.PENGU_LIVE_SHELL === '1';
  },
};
