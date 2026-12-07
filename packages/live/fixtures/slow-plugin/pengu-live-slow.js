// A plugin whose init never ends: the loader lets the client go on without
// it once its time is up.
export function init() {
  (window.__penguLive ??= {}).slow = 'started';
  return new Promise(() => {});
}
