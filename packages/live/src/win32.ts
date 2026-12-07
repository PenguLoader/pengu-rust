// The client's window and process, as Windows sees them.

import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const INSPECTOR = fileURLToPath(new URL('../scripts/inspect-window.ps1', import.meta.url));

export interface WindowState {
  /** Whether the client's main window was found. */
  client: boolean;
  /** The backdrop the core recorded on it: 0 for none. */
  backdrop: number | null;
  /** DWM's immersive dark mode attribute. */
  dark: number | null;
  /** DWM's non-client rendering: 1 where it draws a frame and a shadow. */
  ncrendering: number | null;
  /** Whether Chromium's window was moved up to the client's. */
  chromiumIsChild: boolean | null;
  cefWindowVisible: boolean | null;
  /** DevTools windows, each by whether its title holds userinfo, and its shape. */
  devtools: { userinfo: boolean; shape: string }[];
}

export function inspectWindow(): WindowState {
  const json = execFileSync('pwsh', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', INSPECTOR], {
    encoding: 'utf8',
    windowsHide: true,
  });
  return JSON.parse(json) as WindowState;
}

/** Whether the client runs. */
export function clientRuns(): boolean {
  const out = execFileSync('tasklist', ['/NH', '/FI', 'IMAGENAME eq LeagueClientUx.exe'], {
    encoding: 'utf8',
    windowsHide: true,
  });
  return out.includes('LeagueClientUx.exe');
}

/** The folder of the running client, where it writes debug.log. */
export function clientFolder(): string {
  const path = execFileSync(
    'pwsh',
    ['-NoProfile', '-Command', '(Get-Process LeagueClientUx | Select-Object -First 1).Path'],
    { encoding: 'utf8', windowsHide: true },
  ).trim();
  if (!path) throw new Error('the client does not run');
  return path.slice(0, path.lastIndexOf('\\'));
}
