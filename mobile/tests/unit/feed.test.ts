import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { GatewayError } from '../../src/gateway/errors';
import type { ReadThread, SubscribeThread, ThreadAddress } from '../../src/gateway/protocol';
import { EMPTY_VIEW, TAIL_ROWS, ThreadFeed, type ThreadView } from '../../src/thread/feed';
import { item, said, settle, ThreadDaemon } from '../support/threadDaemon';

const RUN = { agent: 'agt_1', run: 'run_1' };

function feedOf(thread: ThreadAddress = 'lead', seed: ThreadView['items'] = null) {
  let view = EMPTY_VIEW;
  const waiting: (() => void)[] = [];
  const feed = new ThreadFeed('prj_1', thread, (next) => (view = next), seed, (run) => {
    waiting.push(run);
    return () => waiting.splice(waiting.indexOf(run), 1);
  });
  const flush = () => waiting.splice(0).forEach((run) => run());
  return { feed, view: () => view, flush, positions: () => view.items?.map((row) => row.position) ?? null };
}

const rows = (count: number) => Array.from({ length: count }, (_, index) => said(index + 1, 'builder_to_lead', `m${index + 1}`));

describe('following a thread', () => {
  it('reads the whole chat in order and then follows new rows', async () => {
    const daemon = new ThreadDaemon(rows(120));
    const { feed, positions, flush } = feedOf();
    feed.follow(daemon);
    await settle();
    assert.equal(positions()?.length, 120);
    daemon.notify([said(121, 'lead_to_builder', 'new')]);
    flush();
    assert.equal(positions()?.at(-1), 121);
    feed.stop();
  });

  it('opens a long run at its latest rows, and reads the earlier ones only when asked', async () => {
    const total = TAIL_ROWS * 2 + 20;
    const daemon = new ThreadDaemon(rows(total));
    const { feed, view, positions } = feedOf(RUN);
    feed.follow(daemon);
    await settle();
    assert.deepEqual([positions()?.[0], positions()?.at(-1), view().earlier], [total - TAIL_ROWS + 1, total, true]);
    await feed.loadEarlier(daemon);
    assert.deepEqual([positions()?.[0], view().earlier], [21, true]);
    await feed.loadEarlier(daemon);
    assert.deepEqual([positions()?.length, view().earlier], [total, false]);
    const before = daemon.calls.length;
    await feed.loadEarlier(daemon);
    assert.equal(daemon.calls.length, before);
    feed.stop();
  });

  it('draws many rows that arrive together once', async () => {
    const daemon = new ThreadDaemon([]);
    let drawn = 0;
    const later: (() => void)[] = [];
    const feed = new ThreadFeed('prj_1', 'lead', () => drawn++, null, (run) => {
      later.push(run);
      return () => undefined;
    });
    feed.follow(daemon);
    await settle();
    drawn = 0;
    for (const row of rows(30)) {
      daemon.notify([row]);
    }
    later.forEach((run) => run());
    assert.equal(drawn, 1);
    feed.stop();
  });

  it('keeps rows that arrive before the subscription is answered, and ignores another subscription', async () => {
    const daemon = new ThreadDaemon(rows(1));
    daemon.beforeSubscribed = () => {
      daemon.notify([said(2, 'lead_to_builder', 'two')]);
      daemon.notify([said(3, 'lead_to_builder', 'not mine')], 99);
    };
    const { feed, positions, flush } = feedOf();
    feed.follow(daemon);
    await settle();
    daemon.notify([said(4, 'lead_to_builder', 'not mine either')], 99);
    flush();
    assert.deepEqual(positions(), [1, 2]);
    feed.stop();
  });

  it('replaces a row that changes in place', async () => {
    const need = (settled?: object) => item(1, { type: 'need', need: { waiting: {}, settled } }, { streaming: settled === undefined });
    const daemon = new ThreadDaemon([need()]);
    const { feed, view, flush } = feedOf();
    feed.follow(daemon);
    await settle();
    assert.deepEqual((daemon.calls.at(-1)?.params as SubscribeThread).refresh, [1]);
    daemon.notify([need({ at: 2 })]);
    flush();
    assert.deepEqual(view().items?.map((row) => row.body.need), [{ waiting: {}, settled: { at: 2 } }]);
    feed.stop();
  });

  it('shows what was kept while there is no connection, and keeps the last rows when the link drops', async () => {
    const { feed, view, positions } = feedOf('lead', rows(1));
    const first = new ThreadDaemon(rows(2));
    feed.follow(first);
    await settle();
    feed.follow(null);
    assert.deepEqual([positions(), view().current, first.listening], [[1, 2], false, 0]);
    feed.follow(new ThreadDaemon(rows(3)));
    await settle();
    assert.deepEqual([positions(), view().current], [[1, 2, 3], true]);
    feed.stop();
  });

  it('subscribes again when the daemon ends the subscription for falling behind', async () => {
    const daemon = new ThreadDaemon(rows(1));
    const { feed, positions } = feedOf();
    feed.follow(daemon);
    await settle();
    daemon.rows.push(said(2, 'lead_to_builder', 'missed'));
    daemon.emit({ method: 'subscription.closed', params: { subscription: 1, because: 'lagged' } });
    await settle();
    assert.deepEqual([positions(), daemon.listening], [[1, 2], 1]);
    feed.stop();
  });

  it('reports a refused load, recovers, and unsubscribes when the screen closes', async () => {
    const { feed, view } = feedOf();
    const refusing = new ThreadDaemon([]);
    refusing.refuse = new GatewayError('rpc', 'no project', -32002);
    feed.follow(refusing);
    await settle();
    assert.deepEqual([view().problem?.message, refusing.listening], ['no project', 0]);
    const daemon = new ThreadDaemon([]);
    feed.follow(daemon);
    await settle();
    assert.deepEqual([view().problem, view().items], [null, []]);
    feed.stop();
    assert.deepEqual(daemon.calls.at(-1), { method: 'unsubscribe', params: { subscription: 1 } });
  });

  it('asks for a run by its agent and run', async () => {
    const daemon = new ThreadDaemon([]);
    const { feed } = feedOf(RUN);
    feed.follow(daemon);
    await settle();
    assert.deepEqual((daemon.calls[0].params as ReadThread).thread, RUN);
    feed.stop();
  });
});
