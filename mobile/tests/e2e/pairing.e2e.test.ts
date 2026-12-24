import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { after, before, describe, it } from 'node:test';
import { base64 } from '@scure/base';
import { connect, type Endpoint, type GatewayClient } from '../../src/gateway/client';
import { parsePairingCode, encodePairingCode } from '../../src/pairing/offer';
import { pairPhone, PairingFailure, type PairFailureKind } from '../../src/pairing/pair';
import { KEY_ALIAS, type DeviceKeys } from '../../src/pairing/keys';
import { restorePairing } from '../../src/pairing/restore';
import { loadRecord, type RecordStore } from '../../src/pairing/store';
import { createTestDevice, type TestDevice } from '../../tools/standin-gateway/testDevice';
import { startStandin, type Standin } from '../../tools/standin-gateway/server';
import { nodeTlsDialer } from '../support/nodeDialer';

const random = (length: number) => new Uint8Array(randomBytes(length));

function memoryRecords(): RecordStore & { value: () => string | null } {
  let value: string | null = null;
  return {
    read: async () => value,
    write: async (next) => {
      value = next;
    },
    remove: async () => {
      value = null;
    },
    value: () => value,
  };
}

function memoryKeys(device: TestDevice): DeviceKeys & { aliases: Set<string> } {
  const aliases = new Set<string>();
  return {
    aliases,
    create: async (alias) => {
      aliases.add(alias);
      return { publicKey: base64.encode(device.publicKey), hardware: 'software' };
    },
    exists: async (alias) => aliases.has(alias),
    remove: async (alias) => {
      aliases.delete(alias);
    },
    sign: async (_alias, message) => device.sign(message),
  };
}

function gatewayConnect(endpoint: Endpoint): Promise<GatewayClient> {
  return connect(endpoint, { dial: nodeTlsDialer, random });
}

async function failureKind(promise: Promise<unknown>): Promise<PairFailureKind> {
  try {
    await promise;
  } catch (error) {
    assert.ok(error instanceof PairingFailure, `expected PairingFailure, got ${String(error)}`);
    return error.kind;
  }
  assert.fail('expected pairing to fail');
}

describe('pairing against the stand-in gateway', () => {
  let standin: Standin;
  let now = Date.now();

  before(async () => {
    standin = await startStandin({ host: '127.0.0.1', port: 0, now: () => now });
  });

  after(async () => {
    await standin.close();
  });

  function codeFor(fingerprint256 = standin.fingerprint256) {
    const offer = standin.createPairing();
    const text = encodePairingCode({
      gateway: standin.url,
      fingerprint256,
      secret: offer.secret,
      expiresAt: offer.expires_at,
      daemonName: '[fixture] Stand-in desktop',
    });
    return parsePairingCode(text, now);
  }

  it('pairs a phone from a scanned code and stores the record, not the key', async () => {
    const device = createTestDevice();
    const records = memoryRecords();
    const keys = memoryKeys(device);
    const name = 'Анна 📱 телефон';
    const record = await pairPhone(codeFor(), name, { keys, records, connect: gatewayConnect, now: () => now });
    assert.deepEqual(
      standin.devices().map((paired) => paired.name),
      [name],
    );
    assert.equal(record.daemonName, '[fixture] Stand-in desktop');
    assert.equal(record.keyAlias, KEY_ALIAS);
    assert.equal(records.value()?.includes(base64.encode(device.publicKey)), true);
    assert.equal(records.value()?.includes('secret'), false);
    assert.deepEqual(await loadRecord(records), record);
  });

  it('shows a refusal when the same code is used twice', async () => {
    const code = codeFor();
    const device = createTestDevice();
    await pairPhone(code, 'first', { keys: memoryKeys(device), records: memoryRecords(), connect: gatewayConnect, now: () => now });
    const records = memoryRecords();
    const keys = memoryKeys(createTestDevice());
    assert.equal(await failureKind(pairPhone(code, 'second', { keys, records, connect: gatewayConnect, now: () => now })), 'refused');
    assert.equal(keys.aliases.size, 0);
    assert.equal(records.value(), null);
  });

  it('refuses a code whose fingerprint does not match the gateway, before any secret is sent', async () => {
    const wrong = `${'00:'.repeat(31)}00`;
    const code = codeFor(wrong);
    const before = standin.devices().length;
    const records = memoryRecords();
    const keys = memoryKeys(createTestDevice());
    assert.equal(await failureKind(pairPhone(code, 'phone', { keys, records, connect: gatewayConnect, now: () => now })), 'fingerprint');
    assert.equal(standin.devices().length, before);
    assert.equal(keys.aliases.size, 0);
    assert.equal(records.value(), null);
  });

  it('reports no network when nothing listens at the gateway address', async () => {
    const offer = codeFor();
    const closedPort = { ...offer, port: 1 };
    const records = memoryRecords();
    const keys = memoryKeys(createTestDevice());
    assert.equal(await failureKind(pairPhone(closedPort, 'phone', { keys, records, connect: gatewayConnect, now: () => now })), 'network');
    assert.equal(records.value(), null);
  });

  it('after a restart, a paired phone opens straight to its record, and a key with no record is removed', async () => {
    const device = createTestDevice();
    const records = memoryRecords();
    const keys = memoryKeys(device);
    const record = await pairPhone(codeFor(), 'phone', { keys, records, connect: gatewayConnect, now: () => now });
    assert.deepEqual(await restorePairing(records, keys), record);
    await records.remove();
    assert.equal(await restorePairing(records, keys), null);
    assert.equal(keys.aliases.size, 0);
  });
});
