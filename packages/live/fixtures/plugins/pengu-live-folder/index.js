// A folder plugin: what its init is given, and whether its load runs.
const record = (window.__penguLive ??= {});

export function init(context) {
  record.folder = { init: true, meta: context.meta ?? null, rcp: typeof context.rcp };
}

export function load() {
  record.folder.load = true;
}
