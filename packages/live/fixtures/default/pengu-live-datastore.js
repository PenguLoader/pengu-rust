// What a plugin's init sees of the DataStore, which is loaded before it runs.
export function init() {
  (window.__penguLive ??= {}).datastore = {
    seed: DataStore.get('pengu-live-seed'),
    check: DataStore.get('pengu-live-check'),
  };
}
