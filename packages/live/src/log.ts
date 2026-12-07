// The core's log: OutputDebugString, read through the DBWIN buffer by a
// PowerShell listener, one line per message.

import { spawn, type ChildProcess } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const LISTENER = fileURLToPath(new URL('../scripts/dbwin.ps1', import.meta.url));

export interface Line {
  process: string;
  level: string;
  message: string;
}

/** Start listening, into the file `out`, before the client starts. */
export function listen(out: string): ChildProcess {
  return spawn('pwsh', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', LISTENER, '-Out', out], {
    stdio: 'ignore',
    windowsHide: true,
  });
}

/** The lines written by the client and its bootstrap, in order. */
export function clientLines(file: string): Line[] {
  const lines: Line[] = [];
  for (const text of readFileSync(file, 'utf8').split(/\r?\n/)) {
    // time, pid, process, type, then "[pengu] LEVEL message".
    const match = /^\S+\s+\d+\s+(\S+)\s.*?\[pengu\]\s+(\w+)\s+(.*)$/.exec(text);
    if (match && /^(LeagueClientUx|LeagueClientUxRender|rundll32)$/.test(match[1])) {
      lines.push({ process: match[1], level: match[2], message: match[3] });
    }
  }
  return lines;
}

/** How many client lines begin with `start`. */
export const count = (file: string, start: string) =>
  clientLines(file).filter((line) => line.message.startsWith(start)).length;
