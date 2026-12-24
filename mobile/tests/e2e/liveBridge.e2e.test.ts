import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { after, before, describe, it } from 'node:test';
import { base64 } from '@scure/base';
import { connect, type GatewayClient } from '../../src/gateway/client';
import { callMethod } from '../../src/gateway/methods';
import { LinkSession, type LinkSnapshot } from '../../src/link/session';
import { connectDaemon, liveSource } from '../../tools/standin-gateway/daemon';
import { startStandin, type Standin } from '../../tools/standin-gateway/server';
import { createTestDevice } from '../../tools/standin-gateway/testDevice';
import { MOCK_PROJECTS, startMockDaemon, type MockDaemon } from '../support/mockDaemon';
import { nodeTlsDialer } from '../support/nodeDialer';

const HOST = '127.0.0.1';
const random = (length: number) => new Uint8Array(randomBytes(length));
const hello = { build: 'phone', client: 'phone', protocol: 3, replace_if_idle: true };

describe('the live bridge behind the gateway', () => {
  const device = createTestDevice();
  let mock: MockDaemon;
  let standin: Standin;

  const endpoint = () => ({ host: HOST, port: Number(new URL(standin.url).port), fingerprint256: standin.fingerprint256 });
  const dial = (): Promise<GatewayClient> => connect(endpoint(), { dial: nodeTlsDialer, random });

  async function signedIn(): Promise<GatewayClient> {
    const client = await dial();
    await client.signIn(device.publicKey, async (challenge) => device.sign(challenge));
    return client;
  }

  before(async () => {
    mock = await startMockDaemon();
    const source = liveSource(connectDaemon(mock.socketPath, 2_000), () => undefined);
    standin = await startStandin({ host: HOST, port: 0, now: Date.now, source });
    const client = await dial();
    const { secret } = standin.createPairing();
    await callMethod(client, 'pair.redeem', { secret, name: 'phone', key: base64.encode(device.publicKey) });
    client.close();
  });

  after(async () => {
    await standin.close();
    await mock.close();
  });

  it('keeps a connection that has not signed in away from the daemon', async () => {
    const client = await dial();
    assert.equal((await callMethod(client, 'hello', hello)).build, 'live-bridge');
    await assert.rejects(callMethod(client, 'projects.list', {}), { code: -32001 });
    assert.deepEqual(mock.requests, []);
    client.close();
  });

  it('forwards only projects.list, with none of the params the phone sent', async () => {
    const client = await signedIn();
    assert.equal((await callMethod(client, 'hello', hello)).build, mock.build);
    assert.deepEqual((await client.call('projects.list', { extra: 'phone value' })) as unknown, { projects: MOCK_PROJECTS });
    for (const method of ['events.subscribe', 'gateway.pair', 'projects.get', 'projects.create', 'projects.delete', 'daemon.stop', '__proto__']) {
      await assert.rejects(client.call(method, {}), { code: -32601 }, method);
    }
    client.close();
    assert.deepEqual([...new Set(mock.requests.map((request) => request.method))].sort(), ['hello', 'projects.list']);
    for (const request of mock.requests) {
      if (request.method === 'projects.list') {
        assert.deepEqual(request.params, {});
      } else {
        assert.equal(request.params.replace_if_idle, false);
        assert.equal(request.params.client, 'x100-mobile-bridge');
      }
    }
  });

  it('shows the app the real list without the fixture badge', async () => {
    const session = new LinkSession(endpoint(), {
      connect: dial,
      sign: async (challenge) => device.sign(challenge),
      publicKey: device.publicKey,
      now: Date.now,
      later: () => () => undefined,
    });
    const connected = new Promise<LinkSnapshot>((resolve) => {
      session.subscribe((next) => {
        if (next.phase !== 'connecting') {
          resolve(next);
        }
      });
    });
    session.start();
    const snapshot = await connected;
    session.stop();
    assert.equal(snapshot.phase, 'connected');
    assert.equal(snapshot.fixture, false);
    assert.deepEqual(snapshot.projects, MOCK_PROJECTS);
  });
});
