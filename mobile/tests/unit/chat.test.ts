import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { ChatFeed, type ChatState } from '../../src/chat/feed';
import { openQuestions, readRow, type ChatRow } from '../../src/chat/rows';
import { sendMessage, sendProblem } from '../../src/chat/send';
import type { GatewayClient, Status } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import type { Notification } from '../../src/gateway/jsonRpc';
import type { ReadThread, SubscribeThread, ThreadItem } from '../../src/gateway/protocol';

const PROJECT = 'prj_1';
const QUESTION = {
  header: 'Colour',
  options: [
    { label: 'Green', description: 'As in the sketch', recommended: true },
    { label: 'Blue', description: 'As on the site' },
  ],
};

function item(position: number, body: ThreadItem['body'], extra: Partial<ThreadItem> = {}): ThreadItem {
  return { item_id: `row:${position}`, position, at: 1_800_000_000_000 + position, body, ...extra };
}

function said(position: number, route: unknown, text: string, more: Record<string, unknown> = {}): ThreadItem {
  return item(position, { type: 'lead_message', message: `msg_${position}`, route, text, ...more });
}

class Daemon implements GatewayClient {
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
      return { slice: { rows, cursor: rows.at(-1)?.position ?? (after || undefined), more: later.length > limit } };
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

async function settle(): Promise<void> {
  for (let round = 0; round < 10; round++) {
    await new Promise((done) => setImmediate(done));
  }
}

function texts(state: ChatState): string[] | null {
  return state.rows === null ? null : state.rows.map((row) => (row.kind === 'message' ? row.text : row.kind));
}

function feedOf() {
  let state: ChatState = { rows: null, problem: null };
  const feed = new ChatFeed(PROJECT, (next) => {
    state = next;
  });
  return { feed, state: () => state };
}

function rowsOf(items: ThreadItem[]): ChatRow[] {
  return items.map(readRow).filter((row) => row !== null);
}

describe('chat rows', () => {
  it('names who spoke, and leaves out what agents say to each other', () => {
    const between = { between: { from: 'agt_1', to: 'agt_2' } };
    const rows = rowsOf([
      said(1, 'builder_to_lead', 'a'),
      said(2, 'lead_to_builder', 'b'),
      said(3, 'daemon_to_builder', 'c'),
      said(4, between, 'd'),
    ]);
    assert.deepEqual(rows.map((row) => row.kind === 'message' && row.from), ['you', 'lead', 'x100']);
  });

  it('reads a report as finished only when its outcome is completed', () => {
    const report = (outcome: unknown) => readRow(item(1, { type: 'lead_report', outcome, summary: 's' }));
    assert.equal((report('completed') as { completed: boolean }).completed, true);
    assert.equal((report({ failed: { no_progress: { turns: 3 } } }) as { completed: boolean }).completed, false);
  });

  it('shows a need only until it is settled, and skips a row of a kind it does not know', () => {
    const waiting = { kind: { stopped: {} }, since: 1 };
    assert.equal(readRow(item(1, { type: 'need', need: { waiting } }))?.kind, 'need');
    assert.equal(readRow(item(1, { type: 'need', need: { waiting, settled: { at: 2, by: 'builder', how: 'resumed' } } })), null);
    assert.equal(readRow(item(1, { type: 'something_new' })), null);
  });

  it('counts a question as open until a message answers it', () => {
    const asked = said(1, 'lead_to_builder', 'Which?', { question: QUESTION });
    assert.deepEqual(openQuestions(rowsOf([asked])).map((row) => row.question.header), ['Colour']);
    const answer = said(2, 'builder_to_lead', 'Green', { in_reply_to: 'msg_1' });
    assert.deepEqual(openQuestions(rowsOf([asked, answer])), []);
  });
});

describe('chat feed', () => {
  it('loads every page in order and then follows new rows', async () => {
    const daemon = new Daemon(Array.from({ length: 250 }, (_, index) => said(index + 1, 'builder_to_lead', `m${index + 1}`)));
    const { feed, state } = feedOf();
    feed.follow(daemon);
    await settle();
    assert.equal(state().rows?.length, 250);
    assert.equal(daemon.calls.filter((call) => call.method === 'threads.read').length, 3);
    daemon.notify([said(251, 'lead_to_builder', 'new')]);
    assert.equal(texts(state())?.at(-1), 'new');
    feed.stop();
  });

  it('shows an empty chat as loaded', async () => {
    const { feed, state } = feedOf();
    feed.follow(new Daemon([]));
    assert.equal(state().rows, null);
    await settle();
    assert.deepEqual(state(), { rows: [], problem: null });
    feed.stop();
  });

  it('keeps rows that arrive before the subscription is answered, and ignores another subscription', async () => {
    const daemon = new Daemon([said(1, 'builder_to_lead', 'one')]);
    daemon.beforeSubscribed = () => {
      daemon.notify([said(2, 'lead_to_builder', 'two')]);
      daemon.notify([said(3, 'lead_to_builder', 'not mine')], 99);
    };
    const { feed, state } = feedOf();
    feed.follow(daemon);
    await settle();
    daemon.notify([said(4, 'lead_to_builder', 'not mine either')], 99);
    assert.deepEqual(texts(state()), ['one', 'two']);
    feed.stop();
  });

  it('replaces a row that changes in place instead of adding a second one', async () => {
    const need = (settled?: object) => item(1, { type: 'need', need: { waiting: {}, settled } }, { streaming: settled === undefined });
    const daemon = new Daemon([need(), said(2, 'lead_to_builder', 'two')]);
    const { feed, state } = feedOf();
    feed.follow(daemon);
    await settle();
    assert.deepEqual(texts(state()), ['need', 'two']);
    assert.deepEqual((daemon.calls.at(-1)?.params as SubscribeThread).refresh, [1]);
    daemon.notify([need({ at: 2 })]);
    assert.deepEqual(texts(state()), ['two']);
    feed.stop();
  });

  it('keeps the last known rows while the link is down and loads again on the next client', async () => {
    const { feed, state } = feedOf();
    const first = new Daemon([said(1, 'builder_to_lead', 'one')]);
    feed.follow(first);
    await settle();
    feed.follow(null);
    assert.deepEqual(texts(state()), ['one']);
    assert.equal(first.listening, 0);
    feed.follow(new Daemon([said(1, 'builder_to_lead', 'one'), said(2, 'lead_to_builder', 'while away')]));
    await settle();
    assert.deepEqual(texts(state()), ['one', 'while away']);
    feed.stop();
  });

  it('subscribes again when the daemon ends the subscription for falling behind', async () => {
    const daemon = new Daemon([said(1, 'builder_to_lead', 'one')]);
    const { feed, state } = feedOf();
    feed.follow(daemon);
    await settle();
    daemon.rows.push(said(2, 'lead_to_builder', 'missed'));
    daemon.emit({ method: 'subscription.closed', params: { subscription: 1, because: 'lagged' } });
    await settle();
    assert.deepEqual(texts(state()), ['one', 'missed']);
    assert.equal(daemon.listening, 1);
    feed.stop();
  });

  it('reports a refused load, and unsubscribes when the screen closes', async () => {
    const { feed, state } = feedOf();
    const refusing = new Daemon([]);
    refusing.refuse = new GatewayError('rpc', 'no project', -32002);
    feed.follow(refusing);
    await settle();
    assert.equal(state().problem?.message, 'no project');
    assert.equal(refusing.listening, 0);
    const daemon = new Daemon([]);
    feed.follow(daemon);
    await settle();
    assert.equal(state().problem, null);
    feed.stop();
    assert.deepEqual(daemon.calls.at(-1), { method: 'unsubscribe', params: { subscription: 1 } });
  });
});

describe('sending', () => {
  it('names the question it answers and shares no file', async () => {
    const daemon = new Daemon([]);
    assert.equal(await sendMessage(daemon, PROJECT, 'Green', 'msg_1'), null);
    assert.deepEqual(daemon.calls, [
      { method: 'chat.send', params: { project: PROJECT, body: 'Green', attachments: [], in_reply_to: 'msg_1' } },
    ]);
  });

  it("gives the daemon's reason for a refusal, and does not call an unconfirmed message unsent", async () => {
    const daemon = new Daemon([]);
    daemon.refuse = new GatewayError('rpc', 'cannot share a path with @', -32003);
    const refused = await sendMessage(daemon, PROJECT, '@/etc', null);
    assert.ok(refused);
    assert.equal(sendProblem(refused), 'Not sent: cannot share a path with @');
    assert.doesNotMatch(sendProblem(new GatewayError('timeout', 'chat.send timed out')), /Not sent/);
  });
});
