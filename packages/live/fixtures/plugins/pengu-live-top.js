// A top-level plugin: what its init is given, and whether its load runs.
const record = (window.__penguLive ??= {});

export function init(context) {
  record.top = { init: true, meta: context.meta ?? null };
}

export function load() {
  record.top.load = true;
}
