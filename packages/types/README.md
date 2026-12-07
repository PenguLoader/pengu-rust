# @pengujs/types

Public TypeScript types for [Pengu Loader](https://github.com/PenguLoader/PenguLoader) plugin authors.

## Install

```sh
npm install --save-dev @pengujs/types
# or
pnpm add -D @pengujs/types
```

## Use

Either reference the package globally:

```ts
/// <reference types="@pengujs/types" />
```

Or include it in your `tsconfig.json`:

```json
{
  "compilerOptions": {
    "types": ["@pengujs/types"]
  }
}
```

After that, every Pengu surface on `window` is type-checked: `window.Pengu`, `window.Toast`, `window.DataStore`, `window.CommandBar`, `window.Effect`, `window.os`, etc.

## Plugin example

```ts
import type { PluginInitContext } from '@pengujs/types';

export function init({ meta }: PluginInitContext) {
  // The DataStore is loaded before any plugin's init runs.
  const runs = window.DataStore.get<number>('my-plugin-runs', 0)!;
  window.DataStore.set('my-plugin-runs', runs + 1);
  console.log(`${meta?.name ?? 'my-plugin'} has run ${runs + 1} times`);
}

export async function load() {
  // Wait until the write is on disk, before a reload.
  await window.DataStore.flush();
}
```
