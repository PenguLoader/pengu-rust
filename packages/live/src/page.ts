// The client's main page, driven over its debug port.
//
// The main page's URL carries the password of the client's own API
// (`https://riot:<password>@127.0.0.1:<port>/index.html`). It is matched by
// its shape and never printed, and any text passed on from the page goes
// through `scrub` first.

export interface Target {
  id: string;
  type: string;
  url: string;
  webSocketDebuggerUrl?: string;
}

/** Whether a debug target is the client's main page. */
export const isMainPage = (target: Target) =>
  target.type === 'page' &&
  target.url.startsWith('https://riot:') &&
  target.url.endsWith('/index.html');

/** Whether a debug target is a DevTools window's page. */
export const isDevTools = (target: Target) =>
  target.type === 'page' && target.url.startsWith('devtools://');

/** `text` with any userinfo in a URL blanked out. */
export const scrub = (text: string) => text.replace(/:\/\/[^/\s@]*@/g, '://***@');

export async function targets(port: number): Promise<Target[]> {
  const response = await fetch(`http://127.0.0.1:${port}/json`);
  return (await response.json()) as Target[];
}

/** Close a debug target, as a DevTools window's. */
export async function closeTarget(port: number, id: string): Promise<void> {
  await fetch(`http://127.0.0.1:${port}/json/close/${id}`);
}

type Listener = (params: any) => void;

export class Page {
  private nextId = 0;
  private readonly waiting = new Map<number, { resolve: (value: any) => void; reject: (error: Error) => void }>();
  private readonly listeners = new Map<string, Listener[]>();

  private constructor(private readonly socket: WebSocket) {
    socket.addEventListener('message', (event) => {
      const message = JSON.parse(String(event.data));
      const waiter = message.id === undefined ? undefined : this.waiting.get(message.id);
      if (waiter) {
        this.waiting.delete(message.id);
        if (message.error) waiter.reject(new Error(scrub(`${message.error.code}: ${message.error.message}`)));
        else waiter.resolve(message.result);
        return;
      }
      for (const listener of this.listeners.get(message.method) ?? []) listener(message.params);
    });
  }

  /** The client's main page, on the debug port `port`. */
  static async connect(port: number): Promise<Page> {
    const page = (await targets(port)).find(isMainPage);
    if (!page?.webSocketDebuggerUrl) throw new Error('the client has no main page');
    const socket = new WebSocket(page.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      socket.addEventListener('open', resolve, { once: true });
      socket.addEventListener('error', () => reject(new Error('the main page refused the debugger')), { once: true });
    });
    return new Page(socket);
  }

  /** Send a DevTools protocol command. */
  send(method: string, params: object = {}): Promise<any> {
    const id = ++this.nextId;
    this.socket.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => this.waiting.set(id, { resolve, reject }));
  }

  /** Listen to a DevTools protocol event. */
  on(method: string, listener: Listener): void {
    this.listeners.set(method, [...(this.listeners.get(method) ?? []), listener]);
  }

  /** Evaluate `expression` in the page, awaiting a promise it gives. Throws what the page throws. */
  async evaluate(expression: string): Promise<any> {
    const result = await this.send('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    if (result.exceptionDetails) {
      const details = result.exceptionDetails;
      const description: string = details.exception?.description ?? details.text ?? 'an exception';
      throw new Error(scrub(description.split('\n')[0]));
    }
    return result.result.value;
  }

  /**
   * Run `fn` in the page with `args`, and give back what it returns, as JSON
   * carries it. `fn` is sent as its source, so it may use only its arguments
   * and the page's globals, never anything around it here.
   */
  run<A extends unknown[], R>(fn: (...args: A) => R, ...args: A): Promise<Awaited<R>> {
    return this.evaluate(`(${fn.toString()})(...${JSON.stringify(args)})`);
  }

  /**
   * The page's console: what it logged before this call, as the inspector
   * kept it, and what it logs after, as each message comes. Each message's
   * arguments are joined into its text, scrubbed.
   */
  async console(): Promise<ConsoleMessage[]> {
    const messages: ConsoleMessage[] = [];
    this.on('Runtime.consoleAPICalled', (params) => {
      const text = (params.args ?? []).map((arg: any) => String(arg.value ?? arg.description ?? '')).join(' ');
      messages.push({ type: params.type, text: scrub(text) });
    });
    await this.send('Runtime.enable');
    // The inspector reports what it kept as the domain is enabled.
    await pause(300);
    return messages;
  }

  close(): void {
    this.socket.close();
  }
}

export interface ConsoleMessage {
  /** `log`, `info`, `warning`, `error` and the like. */
  type: string;
  text: string;
}

export const pause = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
