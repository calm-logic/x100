import { createConnection, type Socket } from 'node:net';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { PROTOCOL_VERSION, type Project, type Welcome } from '../../src/gateway/protocol';
import type { Source } from './server';

const CLIENT_NAME = 'x100-mobile-bridge';
export const LIVE_BUILD = 'live-bridge';
export const DEFAULT_SOCKET = join(homedir(), '.local', 'share', 'x100', 'x100d.sock');
const DAEMON_UNSUPPORTED_PROTOCOL = -32005;
const REQUEST_TIMEOUT_MS = 10_000;
const MAX_LINE_CHARS = 16 * 1024 * 1024;

type DaemonMethod = 'hello' | 'projects.list';

export class DaemonError extends Error {
  constructor(
    message: string,
    readonly code?: number,
    readonly data?: unknown,
  ) {
    super(message);
    this.name = 'DaemonError';
  }
}

class DroppedError extends DaemonError {}

export type Daemon = {
  welcome(): Promise<Welcome>;
  listProjects(): Promise<Project[]>;
  close(): void;
};

type Pending = {
  resolve: (result: unknown) => void;
  reject: (error: DaemonError) => void;
  timer: ReturnType<typeof setTimeout>;
};

type Link = { connection: DaemonConnection; welcome: Welcome };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

class DaemonConnection {
  private buffer = '';
  private nextId = 1;
  private readonly pending = new Map<number, Pending>();
  closed = false;

  private constructor(
    private readonly socket: Socket,
    private readonly timeoutMs: number,
  ) {
    socket.setEncoding('utf8');
    socket.on('data', (chunk: string) => this.receive(chunk));
    socket.on('error', (error) => this.end(`daemon socket failed: ${error.message}`));
    socket.on('close', () => this.end('daemon socket closed'));
  }

  static open(path: string, timeoutMs: number): Promise<DaemonConnection> {
    return new Promise((resolve, reject) => {
      const socket = createConnection(path);
      const failed = (error: Error) => reject(new DaemonError(`cannot reach x100d at ${path}: ${error.message}`));
      socket.once('error', failed);
      socket.once('connect', () => {
        socket.off('error', failed);
        resolve(new DaemonConnection(socket, timeoutMs));
      });
    });
  }

  request(method: DaemonMethod, params: object): Promise<unknown> {
    if (this.closed) {
      return Promise.reject(new DroppedError('daemon socket closed'));
    }
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new DaemonError(`${method} timed out after ${this.timeoutMs} ms`));
        this.close();
      }, this.timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      this.socket.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
    });
  }

  close(): void {
    this.end('closed by the gateway');
  }

  private receive(chunk: string): void {
    const lines = (this.buffer + chunk).split('\n');
    this.buffer = lines.pop() ?? '';
    for (const line of lines) {
      this.settle(line);
    }
    if (this.buffer.length > MAX_LINE_CHARS) {
      this.end('daemon sent a line that is too long');
    }
  }

  private settle(line: string): void {
    let message: unknown;
    try {
      message = JSON.parse(line);
    } catch {
      this.end('daemon sent a line that is not JSON');
      return;
    }
    if (!isRecord(message) || typeof message.id !== 'number') {
      return;
    }
    const pending = this.pending.get(message.id);
    if (pending === undefined) {
      return;
    }
    this.pending.delete(message.id);
    clearTimeout(pending.timer);
    const error = message.error;
    if (isRecord(error)) {
      pending.reject(new DaemonError(String(error.message), Number(error.code), error.data));
      return;
    }
    pending.resolve(message.result);
  }

  private end(reason: string): void {
    if (this.closed) {
      return;
    }
    this.closed = true;
    this.socket.destroy();
    for (const pending of this.pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(new DroppedError(reason));
    }
    this.pending.clear();
  }
}

function parseWelcome(value: unknown): Welcome {
  if (!isRecord(value) || typeof value.build !== 'string' || typeof value.pid !== 'number') {
    throw new DaemonError('x100d answered hello with an unexpected shape');
  }
  return { build: value.build, pid: value.pid, protocol: PROTOCOL_VERSION, replacing: false };
}

function parseProject(value: unknown): Project {
  if (
    !isRecord(value) ||
    typeof value.agents !== 'number' ||
    typeof value.archived !== 'boolean' ||
    typeof value.dir !== 'string' ||
    typeof value.live !== 'boolean' ||
    typeof value.name !== 'string' ||
    typeof value.project !== 'string'
  ) {
    throw new DaemonError('x100d listed a project with an unexpected shape');
  }
  const { agents, archived, dir, live, name, project } = value;
  return { agents, archived, dir, live, name, project };
}

function parseProjects(value: unknown): Project[] {
  if (!isRecord(value) || !Array.isArray(value.projects)) {
    throw new DaemonError('x100d answered projects.list with an unexpected shape');
  }
  return value.projects.map(parseProject);
}

function otherBuild(error: unknown): string | null {
  if (!(error instanceof DaemonError) || error.code !== DAEMON_UNSUPPORTED_PROTOCOL || !isRecord(error.data)) {
    return null;
  }
  if (error.data.protocol !== PROTOCOL_VERSION) {
    throw new DaemonError(`x100d speaks protocol ${String(error.data.protocol)}, this gateway speaks ${PROTOCOL_VERSION}`);
  }
  return typeof error.data.build === 'string' ? error.data.build : null;
}

export function connectDaemon(socketPath: string, timeoutMs = REQUEST_TIMEOUT_MS): Daemon {
  let build = LIVE_BUILD;
  let current: Promise<Link> | null = null;
  let stopped = false;

  async function greet(): Promise<Link> {
    const connection = await DaemonConnection.open(socketPath, timeoutMs);
    try {
      const hello = { build, client: CLIENT_NAME, protocol: PROTOCOL_VERSION, replace_if_idle: false };
      return { connection, welcome: parseWelcome(await connection.request('hello', hello)) };
    } catch (error) {
      connection.close();
      throw error;
    }
  }

  async function negotiate(): Promise<Link> {
    try {
      return await greet();
    } catch (error) {
      const reported = otherBuild(error);
      if (reported === null) {
        throw error;
      }
      build = reported;
      return greet();
    }
  }

  async function link(): Promise<Link> {
    if (stopped) {
      throw new DaemonError('the gateway is closing');
    }
    const existing = current;
    if (existing !== null) {
      const held = await existing;
      if (!held.connection.closed) {
        return held;
      }
      if (current === existing) {
        current = null;
      }
      return link();
    }
    const opening = negotiate();
    current = opening;
    try {
      return await opening;
    } catch (error) {
      if (current === opening) {
        current = null;
      }
      throw error;
    }
  }

  async function retryingDrop<T>(use: (held: Link) => Promise<T>): Promise<T> {
    try {
      return await use(await link());
    } catch (error) {
      if (!(error instanceof DroppedError)) {
        throw error;
      }
      return use(await link());
    }
  }

  return {
    welcome: () => retryingDrop(async (held) => held.welcome),
    listProjects: () => retryingDrop(async (held) => parseProjects(await held.connection.request('projects.list', {}))),
    close() {
      stopped = true;
      void current?.then((held) => held.connection.close()).catch(() => undefined);
    },
  };
}

export function liveSource(daemon: Daemon, report: (message: string) => void): Source {
  async function reporting<T>(answer: Promise<T>): Promise<T> {
    try {
      return await answer;
    } catch (error) {
      report(error instanceof Error ? error.message : String(error));
      throw error;
    }
  }
  return {
    publicBuild: LIVE_BUILD,
    welcome: () => reporting(daemon.welcome()),
    methods: {
      'projects.list': async () => ({ projects: await reporting(daemon.listProjects()) }),
    },
    close: () => daemon.close(),
  };
}
