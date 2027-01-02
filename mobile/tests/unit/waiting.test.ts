import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { GatewayClient, Status } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import { METHOD_NOT_FOUND_CODE, WRONG_STATE_CODE, type WaitingItem } from '../../src/gateway/protocol';
import { forgetLoaded, heldValue, Loader, NOT_LOADED, OLD_DAEMON, type LoadState } from '../../src/project/loader';
import { entryAt, readWaiting, type Way } from '../../src/waiting/items';
import { NOT_WAITING, sendBack, settle, settleProblem } from '../../src/waiting/settle';

const PROJECT = 'prj_1';

function item(kind: WaitingItem['waiting']['kind'], more: Partial<WaitingItem> = {}): WaitingItem {
  return {
    project: PROJECT,
    name: 'Fernleaf',
    waiting: { kind, since: 1_800_000_000_000 },
    label: 'Held action',
    title: 'Tech wants to run git push',
    detail: null,
    why: null,
    asks_for_a_path: false,
    cut: false,
    ...more,
  };
}

const HELD = { held: { action: 'act_1', agent: 'agt_1' } };
const MERGE = { merge: { action: 'act_2', task: 'tsk_1', agent: 'agt_1' } };

function names(ways: Way[]): string[] {
  return ways.map((way) => (way.way === 'ask' ? way.label : way.way));
}

class Daemon implements GatewayClient {
  status: Status = { state: 'connected' };
  readonly calls: { method: string; params: unknown }[] = [];
  private readonly answers: Promise<unknown>[];

  constructor(...answers: Promise<unknown>[]) {
    this.answers = answers;
  }

  onStatus(): () => void {
    return () => undefined;
  }

  subscribe(): () => void {
    return () => undefined;
  }

  call(method: string, params: unknown): Promise<unknown> {
    this.calls.push({ method, params });
    return this.answers.shift() ?? Promise.resolve({});
  }

  async signIn(): Promise<void> {}

  close(): void {}
}

describe('what waits for the builder', () => {
  it('approves and denies a held action by its own id', async () => {
    const { ways } = readWaiting(item(HELD));
    assert.deepEqual(names(ways), ['Approve', 'Deny']);
    const daemon = new Daemon();
    for (const way of ways) {
      assert.ok(way.way === 'ask');
      assert.equal(await settle(daemon, way.request), null);
    }
    assert.deepEqual(daemon.calls, [
      { method: 'actions.decide', params: { project: PROJECT, action: 'act_1', decision: 'approved' } },
      { method: 'actions.decide', params: { project: PROJECT, action: 'act_1', decision: 'denied' } },
    ]);
  });

  it('offers no approval of a path, or of an action it cannot show whole', () => {
    for (const more of [{ asks_for_a_path: true }, { cut: true }]) {
      const { ways, note } = readWaiting(item(HELD, more));
      assert.deepEqual(names(ways), ['Deny']);
      assert.match(note ?? '', /on the desktop/);
    }
  });

  it('approves a merge by its action and sends it back by its task, with a note', async () => {
    const { ways } = readWaiting(item(MERGE));
    const [approve, back] = ways;
    assert.ok(approve.way === 'ask' && back.way === 'send_back');
    const daemon = new Daemon();
    await settle(daemon, approve.request);
    await sendBack(daemon, back.merge, 'Keep one row.');
    assert.deepEqual(daemon.calls, [
      { method: 'actions.decide', params: { project: PROJECT, action: 'act_2', decision: 'approved' } },
      { method: 'merges.send_back', params: { project: PROJECT, task: 'tsk_1', note: 'Keep one row.' } },
    ]);
  });

  it('is found by its action from a thread, a merge as well as a held action', () => {
    const entries = [item(HELD), item(MERGE), item('paused')].map(readWaiting);
    const found = (project: string, action: string) => entryAt(entries, { project, action })?.label ?? null;
    assert.equal(entryAt(entries, { project: PROJECT, action: 'act_1' })?.kind, 'held');
    assert.equal(entryAt(entries, { project: PROJECT, action: 'act_2' })?.kind, 'merge');
    assert.equal(found('prj_2', 'act_2'), null);
    assert.equal(found(PROJECT, 'act_3'), null);
    for (const entry of entries) {
      assert.equal(entryAt(entries, { id: entry.id }), entry);
    }
  });

  it('says so when the report of a merge is longer than shown', () => {
    assert.equal(readWaiting(item(MERGE)).note, null);
    const { ways, note } = readWaiting(item(MERGE, { cut: true }));
    assert.deepEqual(names(ways), ['Approve', 'send_back']);
    assert.match(note ?? '', /longer than this/);
  });

  it('carries the rated risk, and none from a daemon that does not send it or sends another', () => {
    assert.equal(readWaiting(item(HELD, { risk: 'high' })).risk, 'high');
    assert.equal(readWaiting(item(HELD)).risk, null);
    assert.equal(readWaiting(item(HELD, { risk: 'extreme' })).risk, null);
  });

  it('offers what a phone may do for the rest, and names the desktop for what it may not', () => {
    const offered = (kind: WaitingItem['waiting']['kind']) => names(readWaiting(item(kind)).ways);
    assert.deepEqual(offered({ check: { task: 'tsk_1', agent: 'agt_1' } }), ['Check again', 'send_back']);
    assert.deepEqual(offered('paused'), ['Resume']);
    assert.deepEqual(offered({ question: { message: 'msg_1' } }), ['chat']);
    assert.deepEqual(offered({ stuck: { agent: 'agt_1', why: { unanswered: { messages: ['msg_1'] } } } }), ['chat']);
    const others: WaitingItem['waiting']['kind'][] = [{ budget: { spent: 1, limit: 1 } }, { stuck: { agent: 'agt_1', why: { no_room: [] } } }, { not_known_yet: {} }];
    for (const kind of others) {
      const entry = readWaiting(item(kind));
      assert.deepEqual(entry.ways, []);
      assert.equal(entry.note, 'Settle this on the desktop.');
    }
  });

  it('tells things apart in one project', () => {
    const kinds = [HELD, MERGE, { held: { action: 'act_9', agent: 'agt_1' } }, 'paused', { stopped: { target: { task: 'tsk_1' } } }, { stopped: { target: { task: 'tsk_2' } } }];
    assert.equal(new Set(kinds.map((kind) => readWaiting(item(kind)).id)).size, kinds.length);
  });

  it('says that nothing is confirmed when the answer does not come', async () => {
    const [approve] = readWaiting(item(HELD)).ways;
    assert.ok(approve.way === 'ask');
    const late = await settle(new Daemon(Promise.reject(new GatewayError('timeout', 'late'))), approve.request);
    assert.match(settleProblem(late!), /did not confirm/);
    const refused = await settle(new Daemon(Promise.reject(new GatewayError('rpc', 'the change cannot be read', -32003))), approve.request);
    assert.equal(settleProblem(refused!), 'Not done: the change cannot be read');
    const settled = await settle(new Daemon(Promise.reject(new GatewayError('rpc', 'action act_1 is Denied', WRONG_STATE_CODE))), approve.request);
    assert.equal(settleProblem(settled!), NOT_WAITING);
  });
});

describe('loading', () => {
  function loading(key: string) {
    const shown: LoadState<string>[] = [];
    return { shown, loader: new Loader<string>(key, (state) => shown.push(state)) };
  }
  const daemon = new Daemon();
  const slow = () => {
    let answer: (value: string) => void = () => undefined;
    const promise = new Promise<string>((done) => (answer = done));
    return { read: () => promise, answer };
  };

  it('never shows an older answer over a newer one', async () => {
    const { shown, loader } = loading('newest');
    const first = slow();
    const load = loader.load(daemon, first.read);
    await loader.load(daemon, async () => 'new');
    first.answer('old');
    await load;
    assert.deepEqual(shown, [{ value: 'new', problem: null }]);
  });

  it('shows an answer that comes while the next one is still asked for', async () => {
    const { shown, loader } = loading('steady');
    const first = slow();
    const load = loader.load(daemon, first.read);
    void loader.load(daemon, slow().read);
    first.answer('one');
    await load;
    assert.deepEqual(shown, [{ value: 'one', problem: null }]);
  });

  it('keeps the last value when a load fails, and names a daemon that has no such method', async () => {
    const { shown, loader } = loading('kept');
    const failing = (error: GatewayError) => () => Promise.reject(error);
    await loader.load(daemon, async () => 'one');
    await loader.load(daemon, failing(new GatewayError('timeout', 'late')));
    await loader.load(daemon, failing(new GatewayError('rpc', 'method not found', METHOD_NOT_FOUND_CODE)));
    await loader.load(daemon, failing(new GatewayError('rpc', 'specs are off', WRONG_STATE_CODE)));
    assert.deepEqual(shown.map((state) => state.value), ['one', 'one', 'one', 'one']);
    assert.deepEqual(shown.map((state) => state.problem), [null, NOT_LOADED, OLD_DAEMON, 'specs are off']);
    assert.equal(heldValue('kept'), 'one');
    forgetLoaded();
    assert.equal(heldValue('kept'), null);
  });

  it('shows nothing after it is dropped', async () => {
    const { shown, loader } = loading('dropped');
    const load = loader.load(daemon, async () => 'one');
    loader.drop();
    await load;
    assert.deepEqual(shown, []);
  });
});
