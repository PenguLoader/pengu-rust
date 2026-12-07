/**
 * Public TypeScript types for Pengu Loader plugin authors.
 *
 * Install once and reference globally — every `window.*` Pengu surface
 * (`window.Pengu`, `window.Toast`, `window.DataStore`, `window.CommandBar`,
 * `window.Effect`, `window.os`) becomes type-checked.
 *
 * ```ts
 * /// <reference types="@pengujs/types" />
 * ```
 *
 * Or add `"types": ["@pengujs/types"]` to your tsconfig.json `compilerOptions`.
 */

// =============================================================================
// Plugin module shape
// =============================================================================

/**
 * Context passed to a plugin's `init` function.
 * - `rcp` / `socket` mirror the globals exposed on `window` by the preload.
 * - `meta.name` is the plugin's folder name. Omitted for top-level `name.js` plugins.
 */
export interface PluginInitContext {
  rcp: any;
  socket: any;
  meta?: { name: string };
}

/** Shape of a plugin module. All exports are optional. */
export interface PluginModule {
  /** Runs at preload time, before any RCP plugin announces. Use to set up `rcp.preInit/postInit` hooks. */
  init?: (context: PluginInitContext) => void | Promise<void>;
  /** Registered as a `window` `'load'` listener. Runs after LCUX's HTML is parsed. */
  load?: () => void;
  /** Same as `load` if exported as default. Non-function defaults are ignored at runtime. */
  default?: () => void;
}

// =============================================================================
// CommandBar
// =============================================================================

export interface Action {
  id?: string;
  name: string | (() => string);
  legend?: string | (() => string);
  tags?: string[];
  icon?: string;
  group?: string | (() => string);
  hidden?: boolean;
  perform?: (id?: string) => unknown;
}

export interface CommandBar {
  addAction: (action: Action) => void;
  show: () => void;
  update: () => void;
}

// =============================================================================
// Toast
// =============================================================================

export interface Toast {
  success: (message: string) => void;
  error: (message: string) => void;
  promise: <T>(
    promise: Promise<T>,
    msg: { loading: string; success: string; error: string },
  ) => Promise<T>;
}

// =============================================================================
// DataStore (durable cross-launch key/value)
// =============================================================================

export interface DataStore {
  has: (key: string) => boolean;
  /** Sync read against the in-memory mirror; safe to call from plugin `init`. */
  get: <T = unknown>(key: string, fallback?: T) => T | undefined;
  /**
   * Mutates the in-memory mirror immediately and schedules a debounced async
   * commit (latest-wins coalescing on the native side). Returns `false` only
   * on invalid args; `true` means "accepted and will persist soon."
   */
  set: (key: string, value: unknown) => boolean;
  /** Same async-commit semantics as `set`. Returns `true` if the key existed. */
  remove: (key: string) => boolean;
  /**
   * Force the pending debounced write immediately and resolve once it is
   * durable on disk; rejects when it could not be written. Power-user
   * method — the common path doesn't need it.
   */
  flush: () => Promise<void>;
}

// =============================================================================
// Effect (window vibrancy / theme)
// =============================================================================

export interface ApplyEffectFn {
  (type: 'transparent' | 'blurbehind' | 'acrylic' | 'unified', options?: { color: string }): void;
  (type: 'mica', options?: { material?: 'auto' | 'mica' | 'acrylic' | 'tabbed' }): void;
  (type: 'vibrancy', options: { material: string; alwaysOn?: boolean }): void;
}

export interface Effect {
  apply: ApplyEffectFn;
  clear: () => void;
  setTheme: (theme: 'light' | 'dark') => void;
}

// =============================================================================
// Pengu globals
// =============================================================================

export interface PenguGlobal {
  /** Pengu Loader version (e.g. "v1.2.0"). */
  version: string;
  /** True when the user has the super-potato switch on. */
  superPotato: boolean;
  /**
   * True when the client window has a transparent surface. When `false`,
   * {@link Effect.apply} does nothing — there is no backdrop for a material
   * to show through. Feature-detect before styling around one.
   */
  useTransparency: boolean;
  /** Plugin entry paths discovered on disk (relative to the plugins folder). */
  plugins: string[];
  /** True on macOS, false on Windows. */
  isMac: boolean;
}

export interface OsGlobal {
  name: 'win' | 'mac';
  version: string;
  build: string;
}

// =============================================================================
// Window augmentation
// =============================================================================

/** Every global Pengu puts on `window`. */
export interface PenguWindow {
  Pengu: PenguGlobal;
  os: OsGlobal;

  DataStore: DataStore;
  CommandBar: CommandBar;
  Toast: Toast;
  Effect: Effect;

  openDevTools: () => void;
  openPluginsFolder: (subdir?: string) => void;
  reloadClient: () => void;
  restartClient: () => void;
  getScriptPath: () => string | undefined;
}

declare global {
  interface Window extends PenguWindow {}
}

export {};
