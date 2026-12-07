// Re-exports from `@pengujs/types` (the public plugin-author types package).
// `index.d.ts` already augments `Window`; the `import('@pengujs/types').*` aliases
// below promote the named exports to ambient globals so internal call sites can
// keep referencing `Action` / `Toast` / `DataStore` without per-file imports.

import type * as Pengu from '@pengujs/types'

declare global {
  type Action        = Pengu.Action
  type CommandBar    = Pengu.CommandBar
  type Toast         = Pengu.Toast
  type DataStore     = Pengu.DataStore
  type Effect        = Pengu.Effect
  type ApplyEffectFn = Pengu.ApplyEffectFn

  interface RcpAnnouceEvent extends CustomEvent {
    errorHandler: () => any
    registrationHandler: (registrar: (e: any) => Promise<any>) => Promise<any> | void
  }

  interface Window {
    // League Loader's version global, which the updater still falls back to.
    __llver?: string
  }
}

// `PluginModule` (the loader's import type) lives in `@pengujs/types` —
// import it explicitly where needed instead of polluting the global namespace
// next to the deprecated DOM `Plugin` interface.
