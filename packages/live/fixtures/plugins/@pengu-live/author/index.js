// A plugin in an author's folder, whose default export is its load.
const record = (window.__penguLive ??= {});

export function init(context) {
  record.author = { init: true, meta: context.meta ?? null };
}

export default function () {
  record.author.load = true;
}
