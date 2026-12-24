import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { after, before, describe, it } from 'node:test';
import { base64 } from '@scure/base';
import WebSocket from 'ws';
import { connect, type GatewayClient } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import { callMethod } from '../../src/gateway/methods';
import { PROTOCOL_VERSION, REFUSED_CODE, type Project } from '../../src/gateway/protocol';
import { signInMessage } from '../../src/gateway/signIn';
import { createTestDevice } from '../../tools/standin-gateway/testDevice';
import { startStandin, type Standin } from '../../tools/standin-gateway/server';
import { nodeTlsDialer } from '../support/nodeDialer';

const PAIRING_TTL_MS = 2 * 60 * 1000;
const random = (length: number) => new Uint8Array(randomBytes(length));
const OTHER_FINGERPRINT = `${'00:'.repeat(31)}00`;

function refusal(error: unknown): boolean {
  return error instanceof GatewayError && error.kind === 'rpc' && error.code === REFUSED_CODE && error.message === 'refused';
}

async function expectRefusal(promise: Promise<unknown>): Promise<void> {
  await assert.rejects(promise, refusal);
}

async function dial(standin: Standin, fingerprint256 = standin.fingerprint256): Promise<GatewayClient> {
  return connect({ host: '127.0.0.1', port: Number(new URL(standin.url).port), fingerprint256 }, { dial: nodeTlsDialer, random });
}

describe('app client against the stand-in gateway', () => {
  let standin: Standin;
  let now = Date.now();

  before(async () => {
    standin = await startStandin({ host: '127.0.0.1', port: 0, now: () => now });
  });

  after(async () => {
    await standin.close();
  });

  it('refuses a certificate that does not match, and the gateway sees no upgrade', async () => {
    const before = standin.upgrades();
    await assert.rejects(dial(standin, OTHER_FINGERPRINT), (error: unknown) => error instanceof GatewayError && error.kind === 'certificate');
    assert.equal(standin.upgrades(), before);
  });

  it('answers hello and refuses projects.list before sign-in', async () => {
    const client = await dial(standin);
    const welcome = await callMethod(client, 'hello', {
      build: 'app',
      client: 'x100-app',
      protocol: PROTOCOL_VERSION,
      replace_if_idle: false,
    });
    assert.equal(welcome.protocol, PROTOCOL_VERSION);
    await expectRefusal(callMethod(client, 'projects.list', {}));
    client.close();
  });

  it('pairs with a one-time secret, storing a non-Latin name with emoji', async () => {
    const key = createTestDevice();
    const offer = standin.createPairing();
    const client = await dial(standin);
    const name = 'Анна 📱 телефон';
    await callMethod(client, 'pair.redeem', { secret: offer.secret, name, key: base64.encode(key.publicKey) });
    assert.deepEqual(
      standin.devices().map((device) => device.name),
      [name],
    );
    client.close();
  });

  it('refuses a reused secret with the same refusal', async () => {
    const offer = standin.createPairing();
    const first = await dial(standin);
    await callMethod(first, 'pair.redeem', { secret: offer.secret, name: 'one', key: base64.encode(createTestDevice().publicKey) });
    first.close();
    const second = await dial(standin);
    await expectRefusal(callMethod(second, 'pair.redeem', { secret: offer.secret, name: 'two', key: base64.encode(createTestDevice().publicKey) }));
    second.close();
  });

  it('refuses an expired secret with the same refusal', async () => {
    const offer = standin.createPairing();
    now += PAIRING_TTL_MS;
    const client = await dial(standin);
    await expectRefusal(callMethod(client, 'pair.redeem', { secret: offer.secret, name: 'late', key: base64.encode(createTestDevice().publicKey) }));
    client.close();
  });

  it('refuses a secret the gateway never issued', async () => {
    const client = await dial(standin);
    await expectRefusal(
      callMethod(client, 'pair.redeem', { secret: base64.encode(randomBytes(32)), name: 'guess', key: base64.encode(createTestDevice().publicKey) }),
    );
    client.close();
  });

  it('signs in with the paired key, then lists the fixture projects', async () => {
    const key = createTestDevice();
    const offer = standin.createPairing();
    const pairing = await dial(standin);
    await callMethod(pairing, 'pair.redeem', { secret: offer.secret, name: 'phone', key: base64.encode(key.publicKey) });
    pairing.close();

    const client = await dial(standin);
    await client.signIn(key.publicKey, async (message) => key.sign(message));
    const list = await callMethod(client, 'projects.list', {});
    const projects: Project[] = list.projects;
    assert.ok(projects.length > 0);
    assert.ok(projects.every((project) => project.name.startsWith('[fixture] ')));
    assert.equal(client.status.state, 'connected');
    client.close();
  });

  it('refuses a proof signed by a key that was never paired, and reports auth_failed', async () => {
    const paired = createTestDevice();
    const stranger = createTestDevice();
    const offer = standin.createPairing();
    const pairing = await dial(standin);
    await callMethod(pairing, 'pair.redeem', { secret: offer.secret, name: 'owner', key: base64.encode(paired.publicKey) });
    pairing.close();

    const client = await dial(standin);
    await assert.rejects(client.signIn(stranger.publicKey, async (message) => stranger.sign(message)), refusal);
    assert.deepEqual(client.status, { state: 'auth_failed', reason: 'refused by gateway' });
  });

  it('refuses a proof with a wrong signature for a paired key', async () => {
    const paired = createTestDevice();
    const offer = standin.createPairing();
    const pairing = await dial(standin);
    await callMethod(pairing, 'pair.redeem', { secret: offer.secret, name: 'owner', key: base64.encode(paired.publicKey) });
    pairing.close();

    const client = await dial(standin);
    await assert.rejects(client.signIn(paired.publicKey, async () => randomBytes(64)), refusal);
    assert.equal(client.status.state, 'auth_failed');
  });

  it('refuses a proof signed for another gateway, and one of the bare challenge', async () => {
    const device = createTestDevice();
    const offer = standin.createPairing();
    const pairing = await dial(standin);
    await callMethod(pairing, 'pair.redeem', { secret: offer.secret, name: 'owner', key: base64.encode(device.publicKey) });
    pairing.close();

    const elsewhere = 'AB:'.repeat(31) + 'AB';
    const key = base64.encode(device.publicKey);
    for (const signed of [(challenge: Uint8Array) => signInMessage(elsewhere, challenge), (challenge: Uint8Array) => challenge]) {
      const client = await dial(standin);
      const issued = (await client.call('auth.challenge', { key })) as { challenge: string };
      const signature = base64.encode(device.sign(signed(base64.decode(issued.challenge))));
      await assert.rejects(client.call('auth.prove', { key, signature }), refusal);
      client.close();
    }
  });

  it('sends the fixture event only after the events.subscribe result', async () => {
    const device = createTestDevice();
    const offer = standin.createPairing();
    const pairing = await dial(standin);
    await callMethod(pairing, 'pair.redeem', { secret: offer.secret, name: 'phone', key: base64.encode(device.publicKey) });
    pairing.close();

    const socket = new WebSocket(standin.url, { rejectUnauthorized: false });
    await once(socket, 'open');
    const inbox: Array<Record<string, unknown>> = [];
    const waiting: Array<(message: Record<string, unknown>) => void> = [];
    socket.on('message', (data) => {
      const message = JSON.parse(data.toString()) as Record<string, unknown>;
      const waiter = waiting.shift();
      if (waiter === undefined) {
        inbox.push(message);
        return;
      }
      waiter(message);
    });
    const next = (): Promise<Record<string, unknown>> => {
      const queued = inbox.shift();
      return queued === undefined ? new Promise((resolve) => waiting.push(resolve)) : Promise.resolve(queued);
    };
    const send = (id: number, method: string, params: unknown) => socket.send(JSON.stringify({ jsonrpc: '2.0', id, method, params }));

    send(1, 'auth.challenge', { key: base64.encode(device.publicKey) });
    const challenge = base64.decode(((await next()).result as { challenge: string }).challenge);
    send(2, 'auth.prove', { key: base64.encode(device.publicKey), signature: base64.encode(device.sign(signInMessage(standin.fingerprint256, challenge))) });
    await next();
    send(3, 'events.subscribe', { resume: null });
    const result = await next();
    const event = await next();
    socket.close();

    assert.equal(result.id, 3);
    assert.ok('snapshot' in (result.result as object));
    assert.equal(event.method, 'events.event');
  });

  it('keeps a connection usable after a 1 MB request with non-Latin text and emoji', async () => {
    const key = createTestDevice();
    const offer = standin.createPairing();
    const pairing = await dial(standin);
    await callMethod(pairing, 'pair.redeem', { secret: offer.secret, name: 'phone', key: base64.encode(key.publicKey) });
    pairing.close();

    const client = await dial(standin);
    await client.signIn(key.publicKey, async (message) => key.sign(message));
    const padding = 'ж📱'.repeat(170_000);
    const list = await callMethod(client, 'projects.list', { padding } as unknown as Record<string, never>);
    assert.ok(list.projects.length > 0);
    client.close();
  });
});
