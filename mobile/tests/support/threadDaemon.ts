import type { GatewayClient, Status } from '../../src/gateway/client';
import type { GatewayError } from '../../src/gateway/errors';
import type { Notification } from '../../src/gateway/jsonRpc';
import type { ReadThread, SubscribeThread, ThreadItem } from '../../src/gateway/protocol';

export function item(position: number, body: ThreadItem['body'], extra: Partial<ThreadItem> = {}): ThreadItem {
  return { item_id: `row:${position}`, position, at: 1_800_000_000_000 + position, body, ...extra };
}

export function said(position: number, route: unknown, text: string, more: Record<string, unknown> = {}): ThreadItem {
  return item(position, { type: 'lead_message', message: `msg_${position}`, route, text, ...more });
}

export class ThreadDaemon implements GatewayClient {
  status: Status = { state: 'connected' };
  readonly calls: { method: string; params: unknown }[] = [];
  private subscriptions = 0;
  private readonly listeners = new Set<(notification: Notification) => void>();
  beforeSubscribed: () => void = () => undefined;
  refuse: GatewayError | null = null;

  constructor(readonly rows: ThreadItem[]) {}

  onStatus(): () => void {
    return () => undefined;
  }

  subscribe(listener: (notification: Notification) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  async call(method: string, params: unknown): Promise<unknown> {
    this.calls.push({ method, params });
    if (this.refuse !== null) {
      throw this.refuse;
    }
    if (method === 'threads.read') {
      const { after = 0, limit } = params as ReadThread;
      const later = this.rows.filter((row) => row.position > after);
      const rows = later.slice(0, limit);
      const info = { key: { agent: 'agt_1', run: 'run_1' }, state: 'running', entries: this.rows.at(-1)?.position ?? 0 };
      return { info, slice: { rows, cursor: rows.at(-1)?.position ?? (after || undefined), more: later.length > limit } };
    }
    if (method === 'threads.subscribe') {
      const { refresh = [] } = params as SubscribeThread;
      this.subscriptions++;
      this.beforeSubscribed();
      return { subscription: this.subscriptions, refreshed: this.rows.filter((row) => refresh.includes(row.position)) };
    }
    return {};
  }

  async signIn(): Promise<void> {}

  close(): void {}

  notify(rows: ThreadItem[], subscription = this.subscriptions): void {
    this.emit({ method: 'threads.rows', params: { subscription, rows } });
  }

  emit(notification: Notification): void {
    for (const listener of [...this.listeners]) {
      listener(notification);
    }
  }

  get listening(): number {
    return this.listeners.size;
  }
}

export async function settle(): Promise<void> {
  for (let round = 0; round < 10; round++) {
    await new Promise((done) => setImmediate(done));
  }
}
