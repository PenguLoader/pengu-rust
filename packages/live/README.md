# @pengujs/live

Checks of a running League client with the core loaded. They drive the
client's main page over its debug port, and read what the page cannot see: the
data root's files, the window through Win32, and the core's own log.

## Run

Build once, then run a group. Where League runs, the runner waits for you to
close it: the core reads the config only when the client starts.

```sh
pnpm --filter @pengujs/live build
pnpm --filter @pengujs/live live            # the default group
pnpm --filter @pengujs/live live options-off
pnpm --filter @pengujs/live live slow-plugin
```

The runner:

1. writes the group's config into `%LOCALAPPDATA%\.pengu\config`, with
   `debug_port = 8888`, keeping the config it found;
2. puts the group's fixtures, from `fixtures/<group>`, in the plugins folder,
   refusing to run where any of their names is taken. For the default group,
   it adds a `pengu-live-seed` key to the datastore;
3. listens to the core's log, through the debugger's output;
4. asks you to start League, and waits up to 30 minutes for the main page;
5. runs each suite with `node:test`;
6. puts the config back and removes the fixtures. The datastore suite removes
   its keys through the page; where the client is closed by then, the runner
   removes them from the file.

A run that did not finish is undone by the next one.

| Group | Options and fixtures | Suites |
| --- | --- | --- |
| `default` | the defaults, and `use_devtools = true` | `boot`, `globals`, `plugins`, `rcp`, `listeners`, `assets`, `window`, `loader`, `datastore` |
| `options-off` | `no_logging = true`, `use_transparency = false`, `use_decorations = false` | `options-off` |
| `slow-plugin` | the defaults, and a plugin whose init never ends | `slow-plugin` |

`--shell` also runs the checks that open Explorer windows.

## Writing a suite

A suite is a `node:test` file in `src/suites`, listed in a group in
`src/run.ts`. Code for the page is a function given to `Page.run`. It is
typed by `@pengujs/types`, and sent as its source, so it may use only its
arguments and the page's globals.

The main page's URL carries the password of the client's own API. Nothing
here prints it: the page is found by the shape of its URL, and text from the
page goes through `scrub`.

`pnpm --filter @pengujs/live test` runs the runner's own tests, which need no
client.
