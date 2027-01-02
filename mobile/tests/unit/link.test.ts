import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { Endpoint, GatewayClient, Status } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import { REFUSED_CODE, type Project } from '../../src/gateway/protocol';
import { BACKOFF_MAX_MS, CLOSE_REFRESH_MS, LinkSession, REFRESH_MS, type LinkDeps, type LinkSnapshot } from '../../src/link/session';

type Handler = (params: unknown) => unknown;

class FakeClient implements GatewayClient {
  status: Status = { state: 'connected' };
  readonly log: string[] = [];
  closes = 0;
  refuseSignIn = false;
  private readonly listeners = new Set<(status: Status) => void>();

  constructor(private readonly handlers: Record<string, Handler>) {}

  onStatus(listener: (status: Status) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  subscribe(): () => void {
    return () => undefined;
  }

  call(method: string, params: unknown): Promise<unknown> {
    this.log.push(method);
    const handler = this.handlers[method];
    if (handler === undefined) {
      return Promise.reject(new Error(`no handler for ${method}`));
    }
    return new Promise((done, fail) => {
      try {
        done(handler(params));
      } catch (error) {
        fail(error);
      }
    });
  }

  async signIn(_publicKey: Uint8Array, sign: (message: Uint8Array) => Promise<Uint8Array>): Promise<void> {
    this.log.push('signIn');
    if (this.refuseSignIn) {
      this.emit({ state: 'auth_failed', reason: 'refused by gateway' });
      throw refusal();
    }
    await sign(new Uint8Array(1));
  }

  close(): void {
    this.closes++;
  }

  emit(status: Status): void {
    this.status = status;
    for (const listener of this.listeners) {
      listener(status);
    }
  }
}

type Attempt = FakeClient | GatewayError | Promise<FakeClient>;

function refusal(): GatewayError {
  return new GatewayError('rpc', 'refused', REFUSED_CODE);
}

function fakeClock() {
  let now = 1_800_000_000_000;
  const timers: { at: number; run: () => void; cancelled: boolean }[] = [];
  return {
    now: () => now,
    later(run: () => void, ms: number): () => void {
      const timer = { at: now + ms, run, cancelled: false };
      timers.push(timer);
      return () => {
        timer.cancelled = true;
      };
    },
    delays: () => timers.filter((timer) => !timer.cancelled).map((timer) => timer.at - now),
    async advance(ms: number): Promise<void> {
      const target = now + ms;
      for (;;) {
        const due = timers.filter((timer) => !timer.cancelled && timer.at <= target).sort((a, b) => a.at - b.at)[0];
        if (due === undefined) {
          break;
        }
        due.cancelled = true;
        now = due.at;
        due.run();
        await settle();
      }
      now = target;
      await settle();
    },
  };
}

async function settle(): Promise<void> {
  for (let round = 0; round < 5; round++) {
    await new Promise((done) => setImmediate(done));
  }
}

const ENDPOINT: Endpoint = { host: '127.0.0.1', port: 8443, fingerprint256: `AA:${'BB:'.repeat(30)}CC` };
const PROJECT: Project = { agents: 1, archived: false, dir: '/fixture/one', live: true, name: '[fixture] One', project: 'prj_1' };
const FIXTURE_HELLO = { build: 'standin-gateway', pid: 1, protocol: 3, replacing: false };

function listing(projects: Project[]): Handler {
  return () => ({ projects });
}

function harness(attempts: Attempt[], sign: (message: Uint8Array) => Promise<Uint8Array> = async () => new Uint8Array(0), keepsTrying = false) {
  const clock = fakeClock();
  const queue = [...attempts];
  const connects: number[] = [];
  const deps: LinkDeps = {
    connect: async () => {
      connects.push(clock.now());
      const next = queue.shift();
      if (next === undefined) {
        throw new GatewayError('transport', 'no more attempts scripted');
      }
      if (next instanceof GatewayError) {
        throw next;
      }
      return next;
    },
    sign,
    publicKey: new Uint8Array(3),
    now: clock.now,
    later: clock.later,
    keepsTrying,
  };
  const session = new LinkSession(ENDPOINT, deps);
  return { session, clock, connects };
}

function connected(projects: Project[] = [PROJECT]): FakeClient {
  return new FakeClient({ hello: () => FIXTURE_HELLO, 'projects.list': listing(projects) });
}

describe('link session: connecting and the list', () => {
  it('signs in, says hello, lists projects, and marks the stand-in as a fixture', async () => {
    const client = connected();
    const { session } = harness([client]);
    session.start();
    await settle();
    const state = session.state;
    assert.equal(state.phase, 'connected');
    assert.equal(state.current, true);
    assert.equal(state.fixture, true);
    assert.deepEqual(state.projects, [PROJECT]);
    assert.deepEqual(client.log, ['signIn', 'hello', 'projects.list']);
    session.stop();
  });

  it('hands out its client only while connected, and lists at once and more often when a screen opens', async () => {
    const client = connected();
    const { session, clock } = harness([client]);
    assert.equal(session.state.client, null);
    session.start();
    await settle();
    assert.equal(session.state.client, client);
    const lists = () => client.log.filter((method) => method === 'projects.list').length;
    session.watchClosely(true);
    await settle();
    assert.equal(lists(), 2);
    assert.deepEqual(clock.delays(), [CLOSE_REFRESH_MS]);
    await clock.advance(CLOSE_REFRESH_MS);
    assert.equal(lists(), 3);
    session.watchClosely(false);
    await settle();
    assert.equal(lists(), 4);
    assert.deepEqual(clock.delays(), [REFRESH_MS]);
    client.emit({ state: 'closed', reason: 'gone' });
    assert.equal(session.state.client, null);
    session.stop();
  });

  it('shows zero projects as an empty list, not as an error', async () => {
    const { session } = harness([connected([])]);
    session.start();
    await settle();
    assert.equal(session.state.phase, 'connected');
    assert.deepEqual(session.state.projects, []);
    assert.equal(session.state.problem, null);
    session.stop();
  });

  it('keeps 200 projects, a 300-character name, and non-Latin text with emoji exactly as sent', async () => {
    const name = `${'Ж'.repeat(150)}📱${'x'.repeat(149)}`;
    const many: Project[] = Array.from({ length: 200 }, (_, index) => ({ ...PROJECT, name: `[fixture] ${index}`, project: `prj_${index}` }));
    const long = { ...PROJECT, name: name.slice(0, 300), project: 'prj_long' };
    const mixed = { ...PROJECT, name: 'Проект 项目 🚀 مشروع', project: 'prj_mixed' };
    const { session } = harness([connected([...many, long, mixed])]);
    session.start();
    await settle();
    const projects = session.state.projects ?? [];
    assert.equal(projects.length, 202);
    assert.equal(projects[200].name.length, 300);
    assert.equal(projects[201].name, 'Проект 项目 🚀 مشروع');
    session.stop();
  });

  it('routes to auth failed when the gateway refuses the signature, and stops retrying', async () => {
    const client = connected();
    client.refuseSignIn = true;
    const { session, clock } = harness([client]);
    session.start();
    await settle();
    assert.equal(session.state.phase, 'auth_failed');
    assert.equal(session.state.unpaired, 'refused');
    assert.deepEqual(clock.delays(), []);
    assert.equal(client.closes, 1);
    session.stop();
  });

  it('routes to auth failed with the certificate reason when the pin does not match', async () => {
    const { session, clock } = harness([new GatewayError('certificate', 'does not match')]);
    session.start();
    await settle();
    assert.equal(session.state.phase, 'auth_failed');
    assert.equal(session.state.unpaired, 'certificate');
    assert.deepEqual(clock.delays(), []);
    session.stop();
  });
});

describe('link session: a linked computer', () => {
  it('tries again when it does not know this phone yet or shows another certificate', async () => {
    const early = connected();
    early.refuseSignIn = true;
    const { session, clock } = harness([early, new GatewayError('certificate', 'does not match'), connected()], undefined, true);
    session.start();
    await settle();
    assert.equal(session.state.phase, 'retrying');
    assert.equal(session.state.unpaired, null);
    assert.equal(early.closes, 1);
    await clock.advance(5000);
    assert.equal(session.state.problem, 'certificate');
    await clock.advance(2000);
    assert.equal(session.state.phase, 'connected');
    session.stop();
  });
});

describe('link session: a linked computer that learns the phone late', () => {
  it('is never refused five times in a minute, which would block the phone there', async () => {
    const refusing = Array.from({ length: 20 }, () => {
      const client = connected();
      client.refuseSignIn = true;
      return client;
    });
    const { session, clock, connects } = harness(refusing, undefined, true);
    session.start();
    await settle();
    await clock.advance(5 * 60_000);
    assert.equal(session.state.phase, 'retrying');
    assert.ok(connects.length > 5);
    for (const from of connects) {
      const inTheMinute = connects.filter((at) => at >= from && at < from + 60_000).length;
      assert.ok(inTheMinute < 5, `${inTheMinute} in a minute`);
    }
    session.stop();
  });
});

describe('link session: device key failures', () => {
  it('stops, without retrying, when the device key cannot sign, and says so', async () => {
    const failing = async (): Promise<Uint8Array> => {
      throw new Error('keystore: key not found');
    };
    const client = connected();
    const { session, clock, connects } = harness([client, connected()], failing);
    session.start();
    await settle();
    assert.equal(session.state.phase, 'failed');
    assert.equal(session.state.problem, 'keystore');
    assert.equal(session.state.projects, null);
    assert.deepEqual(clock.delays(), []);
    assert.equal(client.closes, 1);
    await clock.advance(60_000);
    assert.equal(connects.length, 1);
    session.stop();
  });
});

describe('link session: drops, stale list and backoff', () => {
  it('keeps the last list as not current when the link drops, then reconnects and is current again', async () => {
    const first = connected();
    const second = connected([{ ...PROJECT, live: false }]);
    const { session, clock } = harness([first, second]);
    session.start();
    await settle();
    first.emit({ state: 'closed', reason: 'socket closed' });
    await settle();
    const dropped: LinkSnapshot = session.state;
    assert.equal(dropped.phase, 'retrying');
    assert.equal(dropped.problem, 'closed');
    assert.equal(dropped.current, false);
    assert.deepEqual(dropped.projects, [PROJECT]);
    assert.deepEqual(clock.delays(), [1000]);
    await clock.advance(1000);
    assert.equal(session.state.phase, 'connected');
    assert.equal(session.state.current, true);
    assert.equal(session.state.problem, null);
    assert.equal(session.state.projects?.[0].live, false);
    session.stop();
  });

  it('shows each failed attempt and backs off 1, 2, 4, 8, 16 then 30 seconds', async () => {
    const attempts: Attempt[] = Array.from({ length: 7 }, () => new GatewayError('transport', 'no route to host'));
    const { session, clock } = harness(attempts);
    session.start();
    await settle();
    const expected = [1000, 2000, 4000, 8000, 16000, BACKOFF_MAX_MS, BACKOFF_MAX_MS];
    const seen: number[] = [];
    for (const delay of expected) {
      assert.equal(session.state.phase, 'retrying');
      assert.deepEqual(clock.delays(), [delay]);
      seen.push(session.state.attempt);
      await clock.advance(delay);
    }
    assert.deepEqual(seen, [2, 3, 4, 5, 6, 7, 8]);
    assert.equal(session.state.problem, 'transport');
    session.stop();
  });

  it('does not list while a long call runs, so a slow clone does not end the connection', async () => {
    const client = connected();
    const { session, clock } = harness([client]);
    session.start();
    await settle();
    let done: (value: string) => void = () => undefined;
    const clone = session.during(new Promise<string>((resolve) => (done = resolve)));
    session.wake();
    await clock.advance(REFRESH_MS * 5);
    const lists = () => client.log.filter((method) => method === 'projects.list').length;
    assert.equal(lists(), 1);
    done('made');
    assert.equal(await clone, 'made');
    await settle();
    assert.equal(lists(), 2);
    await clock.advance(REFRESH_MS);
    assert.equal(lists(), 3);
    session.stop();
  });

  it('marks a drop during the list refresh as a drop, and keeps the last whole list', async () => {
    let calls = 0;
    const client = new FakeClient({
      hello: () => FIXTURE_HELLO,
      'projects.list': () => {
        calls++;
        if (calls === 1) {
          return { projects: [PROJECT] };
        }
        throw new GatewayError('closed', 'connection closed');
      },
    });
    const { session, clock } = harness([client]);
    session.start();
    await settle();
    await clock.advance(REFRESH_MS);
    const state = session.state;
    assert.equal(state.phase, 'retrying');
    assert.equal(state.problem, 'closed');
    assert.deepEqual(state.projects, [PROJECT]);
    assert.equal(state.current, false);
    session.stop();
  });

  it('shows the gateway as unreachable with no list yet, and retries now on request', async () => {
    const { session, clock, connects } = harness([new GatewayError('timeout', 'connect timed out'), connected()]);
    session.start();
    await settle();
    assert.equal(session.state.phase, 'retrying');
    assert.equal(session.state.problem, 'timeout');
    assert.equal(session.state.projects, null);
    session.retryNow();
    await settle();
    assert.equal(session.state.phase, 'connected');
    assert.equal(connects.length, 2);
    assert.deepEqual(clock.delays(), [REFRESH_MS]);
    session.stop();
  });

  it('reports an unpair while the app is open when the next call is refused', async () => {
    let calls = 0;
    const client = new FakeClient({
      hello: () => FIXTURE_HELLO,
      'projects.list': () => {
        calls++;
        if (calls === 1) {
          return { projects: [PROJECT] };
        }
        throw refusal();
      },
    });
    const { session, clock } = harness([client]);
    session.start();
    await settle();
    await clock.advance(REFRESH_MS);
    assert.equal(session.state.phase, 'auth_failed');
    assert.equal(session.state.unpaired, 'refused');
    assert.deepEqual(clock.delays(), []);
    session.stop();
  });

  it('stops every timer and connection on stop, and ignores a connect that finishes late', async () => {
    let finish: (client: FakeClient) => void = () => undefined;
    const late = new Promise<FakeClient>((done) => {
      finish = done;
    });
    const { session, clock, connects } = harness([new GatewayError('transport', 'no route'), late]);
    session.start();
    await settle();
    session.retryNow();
    session.stop();
    const client = connected();
    finish(client);
    await settle();
    await clock.advance(60_000);
    assert.equal(connects.length, 2);
    assert.equal(client.closes, 1);
    assert.deepEqual(clock.delays(), []);
  });
});
