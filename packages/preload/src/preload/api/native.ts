// @ts-ignore
export const native: Native = window.__native;

// @ts-ignore
delete window.__native;

interface Native {
  OpenDevTools: () => void;
  OpenPluginsFolder: (path?: string) => boolean;
  ReloadClient: () => void;

  SetWindowTheme: (dark: boolean) => void;
  SetWindowVibrancy: (kind: number | null, state?: number) => void;

  // Async DataStore — see crates/core/src/renderer/datastore.rs and
  // packages/preload/src/preload/api/DataStore.ts.
  LoadDataStore:  () => Promise<string>;
  SaveDataStore:  (data: string) => void;          // fire-and-forget
  FlushDataStore: () => Promise<void>;
}