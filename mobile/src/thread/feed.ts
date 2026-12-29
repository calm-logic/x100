import type { GatewayClient } from '../gateway/client';
import { toGatewayError, type GatewayError } from '../gateway/errors';
import type { Notification } from '../gateway/jsonRpc';
import { callMethod } from '../gateway/methods';
import type { SubscriptionClosed, ThreadAddress, ThreadInfo, ThreadItem, ThreadNotice } from '../gateway/protocol';

const PAGE_ROWS = 50;
export const TAIL_ROWS = 150;
export const FLUSH_MS = 50;

export type ThreadView = {
  items: ThreadItem[] | null;
  info: ThreadInfo | null;
  current: boolean;
  earlier: boolean;
  problem: GatewayError | null;
};

export const EMPTY_VIEW: ThreadView = { items: null, info: null, current: false, earlier: false, problem: null };

export type Later = (run: () => void, ms: number) => () => void;

const onTimer: Later = (run, ms) => {
  const timer = setTimeout(run, ms);
  return () => clearTimeout(timer);
};

type Reach = { from: number; info: ThreadInfo | null };

export class ThreadFeed {
  private view: ThreadView;
  private items = new Map<string, ThreadItem>();
  private generation = 0;
  private start: number | null = null;
  private detach: () => void = () => undefined;
  private cancelFlush: (() => void) | null = null;
  private readingEarlier = false;

  constructor(
    private readonly project: string,
    private readonly thread: ThreadAddress,
    private readonly onChange: (view: ThreadView) => void,
    seed: ThreadItem[] | null = null,
    private readonly later: Later = onTimer,
  ) {
    this.view = { ...EMPTY_VIEW, items: seed };
  }

  follow(client: GatewayClient | null): void {
    this.stop();
    if (client !== null) {
      void this.load(client, this.generation);
      return;
    }
    if (this.view.current) {
      this.set({ current: false });
    }
  }

  stop(): void {
    this.generation++;
    this.cancelFlush?.();
    this.cancelFlush = null;
    this.detach();
    this.detach = () => undefined;
  }

  async loadEarlier(client: GatewayClient | null): Promise<void> {
    const end = this.start;
    if (client === null || end === null || end === 0 || this.readingEarlier) {
      return;
    }
    const { generation } = this;
    this.readingEarlier = true;
    try {
      const from = Math.max(0, end - TAIL_ROWS);
      const found = await this.readFrom(client, from, end);
      if (generation === this.generation) {
        this.items = new Map([...found.items, ...this.items]);
        this.start = from;
        this.show();
      }
    } catch (error) {
      if (generation === this.generation) {
        this.set({ problem: toGatewayError(error, 'protocol') });
      }
    } finally {
      this.readingEarlier = false;
    }
  }

  private async load(client: GatewayClient, generation: number): Promise<void> {
    let subscription: number | null = null;
    const early: ThreadNotice[] = [];
    const stopListening = client.subscribe((notification) => {
      const notice = noticeOf(notification, subscription);
      if (notice === null) {
        return;
      }
      if (notice === 'closed') {
        this.follow(client);
        return;
      }
      if (subscription === null) {
        early.push(notice);
        return;
      }
      this.take(notice.rows);
    });
    this.detach = () => {
      stopListening();
      if (subscription !== null && client.status.state === 'connected') {
        callMethod(client, 'unsubscribe', { subscription }).catch(() => undefined);
      }
    };
    try {
      const { from, info } = await this.reach(client);
      const { items, cursor } = await this.readFrom(client, from, null);
      if (generation !== this.generation) {
        return;
      }
      const refresh = [...items.values()].filter((item) => item.streaming === true).map((item) => item.position);
      const answer = await callMethod(client, 'threads.subscribe', { project: this.project, thread: this.thread, after: cursor, refresh });
      if (generation !== this.generation) {
        callMethod(client, 'unsubscribe', { subscription: answer.subscription }).catch(() => undefined);
        return;
      }
      subscription = answer.subscription;
      this.items = items;
      this.start = from;
      const followed = early.filter((notice) => notice.subscription === answer.subscription);
      for (const item of [...(answer.refreshed ?? []), ...followed.flatMap((notice) => notice.rows)]) {
        this.items.set(item.item_id, item);
      }
      this.view = { ...this.view, info: answer.info ?? info, current: true };
      this.show();
    } catch (error) {
      if (generation === this.generation) {
        this.stop();
        this.set({ problem: toGatewayError(error, 'protocol') });
      }
    }
  }

  private async reach(client: GatewayClient): Promise<Reach> {
    if (typeof this.thread === 'string') {
      return { from: 0, info: null };
    }
    const { info } = await callMethod(client, 'threads.read', { project: this.project, thread: this.thread, limit: 1 });
    return { from: Math.max(0, (info?.entries ?? 0) - TAIL_ROWS), info: info ?? null };
  }

  private async readFrom(client: GatewayClient, from: number, until: number | null) {
    const items = new Map<string, ThreadItem>();
    let cursor = from === 0 ? undefined : from;
    for (;;) {
      const params = { project: this.project, thread: this.thread, after: cursor, limit: PAGE_ROWS };
      const { slice } = await callMethod(client, 'threads.read', params);
      const rows = until === null ? slice.rows : slice.rows.filter((item) => item.position <= until);
      for (const item of rows) {
        items.set(item.item_id, item);
      }
      cursor = slice.cursor ?? cursor;
      if (!slice.more || rows.length < slice.rows.length) {
        return { items, cursor };
      }
    }
  }

  private take(rows: ThreadItem[]): void {
    for (const item of rows) {
      this.items.set(item.item_id, item);
    }
    this.cancelFlush ??= this.later(() => this.show(), FLUSH_MS);
  }

  private show(): void {
    this.cancelFlush?.();
    this.cancelFlush = null;
    const items = [...this.items.values()].sort((a, b) => a.position - b.position);
    this.set({ items, earlier: (this.start ?? 0) > 0, problem: null });
  }

  private set(part: Partial<ThreadView>): void {
    this.view = { ...this.view, ...part };
    this.onChange(this.view);
  }
}

function noticeOf({ method, params }: Notification, subscription: number | null): ThreadNotice | 'closed' | null {
  if (method === 'threads.rows') {
    const notice = params as ThreadNotice;
    return subscription === null || notice.subscription === subscription ? notice : null;
  }
  if (method === 'subscription.closed' && (params as SubscriptionClosed).subscription === subscription) {
    return 'closed';
  }
  return null;
}
