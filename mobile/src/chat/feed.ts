import type { GatewayClient } from '../gateway/client';
import { toGatewayError, type GatewayError } from '../gateway/errors';
import type { Notification } from '../gateway/jsonRpc';
import { callMethod } from '../gateway/methods';
import { LEAD_THREAD, type SubscriptionClosed, type ThreadItem, type ThreadNotice } from '../gateway/protocol';
import { readRow, type ChatRow } from './rows';

const PAGE_ROWS = 100;

export type ChatState = { rows: ChatRow[] | null; problem: GatewayError | null };

type Loaded = { items: Map<string, ThreadItem>; cursor: number | undefined };

function inOrder(items: Map<string, ThreadItem>): ChatRow[] {
  return [...items.values()]
    .sort((a, b) => a.position - b.position)
    .map(readRow)
    .filter((row) => row !== null);
}

export class ChatFeed {
  private state: ChatState = { rows: null, problem: null };
  private items = new Map<string, ThreadItem>();
  private generation = 0;
  private detach: () => void = () => undefined;

  constructor(
    private readonly project: string,
    private readonly onChange: (state: ChatState) => void,
  ) {}

  follow(client: GatewayClient | null): void {
    this.stop();
    if (client !== null) {
      void this.load(client, this.generation);
    }
  }

  stop(): void {
    this.generation++;
    this.detach();
    this.detach = () => undefined;
  }

  private async load(client: GatewayClient, generation: number): Promise<void> {
    let subscription: number | null = null;
    const early: ThreadNotice[] = [];
    const stopListening = client.subscribe((notification) => {
      const notice = this.noticeOf(notification, subscription);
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
      const { items, cursor } = await this.readAll(client);
      if (generation !== this.generation) {
        return;
      }
      const open = [...items.values()].filter((item) => item.streaming === true).map((item) => item.position);
      const answer = await callMethod(client, 'threads.subscribe', {
        project: this.project,
        thread: LEAD_THREAD,
        after: cursor,
        refresh: open,
      });
      if (generation !== this.generation) {
        callMethod(client, 'unsubscribe', { subscription: answer.subscription }).catch(() => undefined);
        return;
      }
      subscription = answer.subscription;
      this.items = items;
      const followed = early.filter((notice) => notice.subscription === answer.subscription);
      this.take([...(answer.refreshed ?? []), ...followed.flatMap((notice) => notice.rows)]);
    } catch (error) {
      if (generation === this.generation) {
        this.stop();
        this.set({ ...this.state, problem: toGatewayError(error, 'protocol') });
      }
    }
  }

  private async readAll(client: GatewayClient): Promise<Loaded> {
    const items = new Map<string, ThreadItem>();
    let cursor: number | undefined;
    for (;;) {
      const params = { project: this.project, thread: LEAD_THREAD, after: cursor, limit: PAGE_ROWS };
      const { slice } = await callMethod(client, 'threads.read', params);
      for (const item of slice.rows) {
        items.set(item.item_id, item);
      }
      cursor = slice.cursor ?? cursor;
      if (!slice.more) {
        return { items, cursor };
      }
    }
  }

  private noticeOf({ method, params }: Notification, subscription: number | null): ThreadNotice | 'closed' | null {
    if (method === 'threads.rows') {
      const notice = params as ThreadNotice;
      return subscription === null || notice.subscription === subscription ? notice : null;
    }
    if (method === 'subscription.closed' && (params as SubscriptionClosed).subscription === subscription) {
      return 'closed';
    }
    return null;
  }

  private take(rows: ThreadItem[]): void {
    for (const item of rows) {
      this.items.set(item.item_id, item);
    }
    this.set({ rows: inOrder(this.items), problem: null });
  }

  private set(state: ChatState): void {
    this.state = state;
    this.onChange(state);
  }
}
