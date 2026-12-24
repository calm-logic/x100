import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, describe, it } from 'node:test';
import { base64 } from '@scure/base';
import { connect, type Endpoint, type GatewayClient } from '../../src/gateway/client';
import { callMethod } from '../../src/gateway/methods';
import { LinkSession, type LinkSnapshot } from '../../src/link/session';
import { createTestDevice, type TestDevice } from '../../tools/standin-gateway/testDevice';
import { startStandin, type Standin } from '../../tools/standin-gateway/server';
import { nodeTlsDialer } from '../support/nodeDialer';

const random = (length: number) => new Uint8Array(randomBytes(length));
const HOST = '127.0.0.1';

function endpointOf(standin: Standin): Endpoint {
  return { host: HOST, port: Number(new URL(standin.url).port), fingerprint256: standin.fingerprint256 };
}

async function dial(endpoint: Endpoint): Promise<GatewayClient> {
  return connect(endpoint, { dial: nodeTlsDialer, random });
}

async function pair(standin: Standin, device: TestDevice): Promise<void> {
  const offer = standin.createPairing();
  const client = await dial(endpointOf(standin));
  await callMethod(client, 'pair.redeem', { secret: offer.secret, name: 'phone', key: base64.encode(device.publicKey) });
  client.close();
}

function sessionFor(endpoint: Endpoint, device: TestDevice): { session: LinkSession; latest: () => LinkSnapshot } {
  let snapshot: LinkSnapshot | null = null;
  const session = new LinkSession(endpoint, {
    connect: (target) => connect(target, { dial: nodeTlsDialer, random }),
    sign: async (challenge) => device.sign(challenge),
    publicKey: device.publicKey,
    now: Date.now,
    later: (run, ms) => {
      const timer = setTimeout(run, ms);
      return () => clearTimeout(timer);
    },
  });
  session.subscribe((next) => {
    snapshot = next;
  });
  return { session, latest: () => snapshot ?? session.state };
}

async function waitFor(condition: () => boolean, what: string, timeoutMs = 20_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!condition()) {
    if (Date.now() > deadline) {
      assert.fail(`timed out waiting for ${what}`);
    }
    await new Promise((done) => setTimeout(done, 50));
  }
}

describe('link session against the stand-in gateway', () => {
  const stops: Array<() => void> = [];
  const servers: Standin[] = [];
  const dirs: string[] = [];
  const stateFile = () => {
    const dir = mkdtempSync(join(tmpdir(), 'x100-link-'));
    dirs.push(dir);
    return join(dir, 'state.json');
  };

  after(async () => {
    for (const stop of stops) {
      stop();
    }
    for (const server of servers) {
      await server.close().catch(() => undefined);
    }
    for (const dir of dirs) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it('signs in with the paired key, lists the fixture projects, and is refused after an unpair', async () => {
    const statePath = stateFile();
    const standin = await startStandin({ host: HOST, port: 0, now: Date.now, statePath });
    servers.push(standin);
    const device = createTestDevice();
    await pair(standin, device);
    const { session, latest } = sessionFor(endpointOf(standin), device);
    stops.push(() => session.stop());
    session.start();
    await waitFor(() => latest().phase === 'connected', 'the first connection');
    assert.equal(latest().fixture, true);
    assert.equal(latest().projects?.length, 2);
    assert.ok(latest().projects?.every((project) => project.name.startsWith('[fixture] ')));

    assert.equal(standin.unpairAll(), 1);
    await waitFor(() => latest().phase === 'auth_failed', 'the refusal after the unpair');
    assert.equal(latest().unpaired, 'refused');
    session.stop();
  });

  it('shows the last list as not current when the stand-in stops, and recovers when it restarts on the same state', async () => {
    const statePath = stateFile();
    const first = await startStandin({ host: HOST, port: 0, now: Date.now, statePath });
    servers.push(first);
    const port = Number(new URL(first.url).port);
    const device = createTestDevice();
    await pair(first, device);
    const { session, latest } = sessionFor(endpointOf(first), device);
    stops.push(() => session.stop());
    session.start();
    await waitFor(() => latest().phase === 'connected', 'the first connection');

    await first.close();
    await waitFor(() => latest().phase === 'retrying', 'the banner after the stop');
    assert.equal(latest().current, false);
    assert.equal(latest().projects?.length, 2);

    const second = await startStandin({ host: HOST, port, now: Date.now, statePath });
    servers.push(second);
    await waitFor(() => latest().phase === 'connected', 'the reconnect after the restart', 30_000);
    assert.equal(latest().current, true);
    assert.equal(second.devices().length, 1);
    session.stop();
  });
});
