import type { Endpoint, GatewayClient, Status } from '../gateway/client';
import { GatewayError, toGatewayError, type GatewayErrorKind } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import { PROTOCOL_VERSION, REFUSED_CODE, type Project } from '../gateway/protocol';

export const CLIENT_NAME = 'x100-mobile';
export const STAND_IN_BUILD = 'standin-gateway';
export const BACKOFF_BASE_MS = 1_000;
export const BACKOFF_MAX_MS = 30_000;
export const REFUSED_BACKOFF_BASE_MS = 5_000;
export const REFRESH_MS = 10_000;
export const CLOSE_REFRESH_MS = 3_000;

export type LinkPhase = 'connecting' | 'connected' | 'retrying' | 'auth_failed' | 'failed';
export type UnpairReason = 'refused' | 'certificate';

export type LinkSnapshot = {
  phase: LinkPhase;
  attempt: number;
  retryAt: number | null;
  problem: GatewayErrorKind | null;
  unpaired: UnpairReason | null;
  projects: Project[] | null;
  listedAt: number | null;
  current: boolean;
  fixture: boolean;
  client: GatewayClient | null;
};

export type LinkDeps = {
  connect: (endpoint: Endpoint) => Promise<GatewayClient>;
  sign: (message: Uint8Array) => Promise<Uint8Array>;
  publicKey: Uint8Array;
  now: () => number;
  keepsTrying?: boolean;
  later: (run: () => void, ms: number) => () => void;
};

export type KnownProjects = { projects: Project[]; listedAt: number };

export const INITIAL_SNAPSHOT: LinkSnapshot = {
  phase: 'connecting',
  attempt: 1,
  retryAt: null,
  problem: null,
  unpaired: null,
  projects: null,
  listedAt: null,
  current: false,
  fixture: false,
  client: null,
};

export function backoffMs(failures: number, baseMs = BACKOFF_BASE_MS): number {
  return Math.min(baseMs * 2 ** (failures - 1), BACKOFF_MAX_MS);
}

function isRefusal(error: unknown): boolean {
  return error instanceof GatewayError && error.kind === 'rpc' && error.code === REFUSED_CODE;
}

export class LinkSession {
  private snapshot: LinkSnapshot;
  private failures = 0;
  private generation = 0;
  private client: GatewayClient | null = null;
  private refreshMs = REFRESH_MS;
  private longCalls = 0;
  private cancelTimer: (() => void) | null = null;
  private readonly listeners = new Set<(snapshot: LinkSnapshot) => void>();

  constructor(
    private readonly endpoint: Endpoint,
    private readonly deps: LinkDeps,
    lastKnown: KnownProjects | null = null,
  ) {
    this.snapshot = { ...INITIAL_SNAPSHOT, ...lastKnown };
  }

  get state(): LinkSnapshot {
    return this.snapshot;
  }

  subscribe(listener: (snapshot: LinkSnapshot) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  start(): void {
    this.attempt();
  }

  retryNow(): void {
    if (this.snapshot.phase === 'retrying') {
      this.attempt();
    }
  }

  watchClosely(on: boolean): void {
    this.refreshMs = on ? CLOSE_REFRESH_MS : REFRESH_MS;
    void this.refreshNow();
  }

  async refreshNow(): Promise<void> {
    if (this.snapshot.phase === 'connected' && this.longCalls === 0) {
      this.clearTimer();
      await this.refresh(this.generation);
    }
  }

  async during<T>(longCall: Promise<T>): Promise<T> {
    this.longCalls++;
    if (this.snapshot.phase === 'connected') {
      this.clearTimer();
    }
    try {
      return await longCall;
    } finally {
      this.longCalls--;
      void this.refreshNow();
    }
  }

  async wake(): Promise<void> {
    this.retryNow();
    await this.refreshNow();
  }

  stop(): void {
    this.generation++;
    this.clearTimer();
    this.closeClient();
    this.listeners.clear();
  }

  private set(next: LinkSnapshot): void {
    this.snapshot = next;
    for (const listener of this.listeners) {
      listener(next);
    }
  }

  private clearTimer(): void {
    this.cancelTimer?.();
    this.cancelTimer = null;
  }

  private closeClient(): void {
    const client = this.client;
    this.client = null;
    client?.close();
  }

  private attempt(): void {
    this.generation++;
    this.clearTimer();
    this.set({ ...this.snapshot, phase: 'connecting', attempt: this.failures + 1, retryAt: null, problem: null });
    void this.connectFlow(this.generation);
  }

  private async connectFlow(generation: number): Promise<void> {
    let client: GatewayClient;
    try {
      client = await this.deps.connect(this.endpoint);
    } catch (error) {
      this.fail(generation, error);
      return;
    }
    if (generation !== this.generation) {
      client.close();
      return;
    }
    this.client = client;
    client.onStatus((status) => this.onStatus(generation, status));
    try {
      await client.signIn(this.deps.publicKey, (message) => this.signWithKey(message));
      await this.open(generation, client);
    } catch (error) {
      this.fail(generation, error);
    }
  }

  private async signWithKey(message: Uint8Array): Promise<Uint8Array> {
    try {
      return await this.deps.sign(message);
    } catch {
      throw new GatewayError('keystore', 'the device key could not sign');
    }
  }

  private async open(generation: number, client: GatewayClient): Promise<void> {
    const welcome = await callMethod(client, 'hello', {
      build: CLIENT_NAME,
      client: CLIENT_NAME,
      protocol: PROTOCOL_VERSION,
      replace_if_idle: false,
    });
    const list = await callMethod(client, 'projects.list', {});
    if (generation !== this.generation) {
      return;
    }
    this.failures = 0;
    this.set({
      phase: 'connected',
      attempt: 0,
      retryAt: null,
      problem: null,
      unpaired: null,
      projects: list.projects,
      listedAt: this.deps.now(),
      current: true,
      fixture: welcome.build === STAND_IN_BUILD,
      client,
    });
    this.scheduleRefresh(generation);
  }

  private scheduleRefresh(generation: number): void {
    this.clearTimer();
    if (this.longCalls === 0) {
      this.cancelTimer = this.deps.later(() => void this.refresh(generation), this.refreshMs);
    }
  }

  private async refresh(generation: number): Promise<void> {
    const client = this.client;
    if (client === null || generation !== this.generation) {
      return;
    }
    try {
      const list = await callMethod(client, 'projects.list', {});
      if (generation !== this.generation) {
        return;
      }
      this.set({ ...this.snapshot, projects: list.projects, listedAt: this.deps.now(), current: true });
      this.scheduleRefresh(generation);
    } catch (error) {
      this.fail(generation, error);
    }
  }

  private onStatus(generation: number, status: Status): void {
    if (generation !== this.generation) {
      return;
    }
    if (status.state === 'auth_failed') {
      this.fail(generation, new GatewayError('rpc', 'refused', REFUSED_CODE));
    } else if (status.state === 'closed') {
      this.fail(generation, new GatewayError('closed', status.reason));
    }
  }

  private fail(generation: number, error: unknown): void {
    if (generation !== this.generation) {
      return;
    }
    const { keepsTrying = false } = this.deps;
    if (isRefusal(error) && !keepsTrying) {
      this.unpair('refused');
      return;
    }
    const kind = toGatewayError(error, 'protocol').kind;
    if (kind === 'certificate' && !keepsTrying) {
      this.unpair('certificate');
      return;
    }
    if (kind === 'keystore') {
      this.halt(kind);
      return;
    }
    this.generation++;
    this.closeClient();
    this.failures++;
    const delay = backoffMs(this.failures, isRefusal(error) ? REFUSED_BACKOFF_BASE_MS : BACKOFF_BASE_MS);
    this.clearTimer();
    this.cancelTimer = this.deps.later(() => this.attempt(), delay);
    this.set({
      ...this.snapshot,
      phase: 'retrying',
      attempt: this.failures + 1,
      retryAt: this.deps.now() + delay,
      problem: kind,
      current: false,
      client: null,
    });
  }

  private halt(problem: GatewayErrorKind): void {
    this.generation++;
    this.clearTimer();
    this.closeClient();
    this.set({ ...this.snapshot, phase: 'failed', problem, retryAt: null, current: false, client: null });
  }

  private unpair(reason: UnpairReason): void {
    this.generation++;
    this.clearTimer();
    this.closeClient();
    this.set({ ...this.snapshot, phase: 'auth_failed', unpaired: reason, current: false, client: null });
  }
}
