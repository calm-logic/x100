import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { Endpoint, GatewayClient } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import { REFUSED_CODE } from '../../src/gateway/protocol';
import { KEY_ALIAS, type CreatedKey, type DeviceKeys } from '../../src/pairing/keys';
import type { PairingOffer } from '../../src/pairing/offer';
import { pairPhone, PairingFailure, type PairFailureKind } from '../../src/pairing/pair';
import { restorePairing } from '../../src/pairing/restore';
import { loadRecord, type DeviceRecord, type RecordStore } from '../../src/pairing/store';

const NOW = 1_800_000_000_000;
const SECRET = 'c2VjcmV0LXNlY3JldC1zZWNyZXQtc2VjcmV0LXNlY3JldA==';
const PUBLIC_KEY = 'cHVibGljLWtleQ==';

function offer(): PairingOffer {
  return {
    gateway: 'wss://100.64.0.7:8443',
    host: '100.64.0.7',
    port: 8443,
    fingerprint256: 'AA:'.repeat(31) + 'AA',
    secret: SECRET,
    expiresAt: NOW + 120_000,
    daemonName: 'Desktop',
  };
}

function fakeKeys(options: { createFails?: boolean; hardware?: 'hardware' | 'software' } = {}) {
  const aliases = new Set<string>();
  const keys: DeviceKeys & { created: number } = {
    created: 0,
    create: async (alias): Promise<CreatedKey> => {
      keys.created++;
      if (options.createFails) {
        throw new Error('no keystore');
      }
      aliases.add(alias);
      return { publicKey: PUBLIC_KEY, hardware: options.hardware ?? 'hardware' };
    },
    exists: async (alias) => aliases.has(alias),
    remove: async (alias) => {
      aliases.delete(alias);
    },
    sign: async () => new Uint8Array(0),
  };
  return { keys, aliases };
}

function fakeRecords(initial: string | null = null) {
  let value = initial;
  const records: RecordStore = {
    read: async () => value,
    write: async (next) => {
      value = next;
    },
    remove: async () => {
      value = null;
    },
  };
  return { records, current: () => value };
}

type Redeem = { secret: string; name: string; key: string };

function fakeConnect(options: { error?: GatewayError; redeemError?: GatewayError; seen?: Redeem[]; endpoints?: Endpoint[] } = {}) {
  let closed = 0;
  const connect = async (endpoint: Endpoint): Promise<GatewayClient> => {
    options.endpoints?.push(endpoint);
    if (options.error !== undefined) {
      throw options.error;
    }
    const client = {
      call: async (_method: string, params: unknown) => {
        options.seen?.push(params as Redeem);
        if (options.redeemError !== undefined) {
          throw options.redeemError;
        }
        return {};
      },
      close: () => {
        closed++;
      },
    };
    return client as unknown as GatewayClient;
  };
  return { connect, closed: () => closed };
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

describe('pairing a phone', () => {
  it('redeems the secret with the public key and the phone name, then stores the device record', async () => {
    const { keys, aliases } = fakeKeys();
    const { records, current } = fakeRecords();
    const seen: Redeem[] = [];
    const endpoints: Endpoint[] = [];
    const name = 'Анна 📱';
    const record = await pairPhone(offer(), name, { keys, records, connect: fakeConnect({ seen, endpoints }).connect, now: () => NOW });
    assert.deepEqual(seen, [{ secret: SECRET, name, key: PUBLIC_KEY }]);
    assert.deepEqual(endpoints, [{ host: '100.64.0.7', port: 8443, fingerprint256: 'AA:'.repeat(31) + 'AA' }]);
    assert.equal(record.keyBacking, 'hardware');
    assert.equal(record.keyAlias, KEY_ALIAS);
    assert.equal(aliases.has(KEY_ALIAS), true);
    assert.deepEqual(await loadRecord({ read: async () => current(), write: async () => undefined, remove: async () => undefined }), record);
    assert.equal(current()?.includes(SECRET), false);
  });

  it('closes the gateway connection after redeeming', async () => {
    const { keys } = fakeKeys();
    const { records } = fakeRecords();
    const connection = fakeConnect();
    await pairPhone(offer(), 'phone', { keys, records, connect: connection.connect, now: () => NOW });
    assert.equal(connection.closed(), 1);
  });

  it('records a software key when the device has no secure hardware', async () => {
    const { keys } = fakeKeys({ hardware: 'software' });
    const { records } = fakeRecords();
    const record: DeviceRecord = await pairPhone(offer(), 'phone', { keys, records, connect: fakeConnect().connect, now: () => NOW });
    assert.equal(record.keyBacking, 'software');
  });

  it('refuses an expired code before creating any key', async () => {
    const { keys } = fakeKeys();
    const { records, current } = fakeRecords();
    const expired = { ...offer(), expiresAt: NOW };
    assert.equal(await failureKind(pairPhone(expired, 'phone', { keys, records, connect: fakeConnect().connect, now: () => NOW })), 'expired');
    assert.equal(keys.created, 0);
    assert.equal(current(), null);
  });

  it('shows a refusal for a wrong, used or expired secret and leaves nothing behind', async () => {
    const { keys, aliases } = fakeKeys();
    const { records, current } = fakeRecords();
    const refused = new GatewayError('rpc', 'refused', REFUSED_CODE);
    assert.equal(await failureKind(pairPhone(offer(), 'phone', { keys, records, connect: fakeConnect({ redeemError: refused }).connect, now: () => NOW })), 'refused');
    assert.equal(aliases.size, 0);
    assert.equal(current(), null);
  });

  it('stops on a fingerprint mismatch before sending the secret', async () => {
    const { keys, aliases } = fakeKeys();
    const { records, current } = fakeRecords();
    const seen: Redeem[] = [];
    const mismatch = new GatewayError('certificate', 'gateway certificate does not match the pinned fingerprint');
    assert.equal(await failureKind(pairPhone(offer(), 'phone', { keys, records, connect: fakeConnect({ error: mismatch, seen }).connect, now: () => NOW })), 'fingerprint');
    assert.deepEqual(seen, []);
    assert.equal(aliases.size, 0);
    assert.equal(current(), null);
  });

  it('reports no network for a failed connection, a timeout or a drop during redeem', async () => {
    for (const error of [
      new GatewayError('transport', 'no route to host'),
      new GatewayError('timeout', 'connect timed out'),
    ]) {
      const { keys } = fakeKeys();
      const { records } = fakeRecords();
      assert.equal(await failureKind(pairPhone(offer(), 'phone', { keys, records, connect: fakeConnect({ error }).connect, now: () => NOW })), 'network');
    }
    const { keys } = fakeKeys();
    const { records, current } = fakeRecords();
    const dropped = new GatewayError('closed', 'connection closed: socket closed');
    assert.equal(await failureKind(pairPhone(offer(), 'phone', { keys, records, connect: fakeConnect({ redeemError: dropped }).connect, now: () => NOW })), 'network');
    assert.equal(current(), null);
  });

  it('reports a key that cannot be created and does not connect', async () => {
    const { keys } = fakeKeys({ createFails: true });
    const { records } = fakeRecords();
    const connection = fakeConnect();
    assert.equal(await failureKind(pairPhone(offer(), 'phone', { keys, records, connect: connection.connect, now: () => NOW })), 'keystore');
  });

  it('removes the key when the record cannot be saved', async () => {
    const { keys, aliases } = fakeKeys();
    const records: RecordStore = {
      read: async () => null,
      write: async () => {
        throw new Error('disk full');
      },
      remove: async () => undefined,
    };
    assert.equal(await failureKind(pairPhone(offer(), 'phone', { keys, records, connect: fakeConnect().connect, now: () => NOW })), 'storage');
    assert.equal(aliases.size, 0);
  });
});

describe('restoring a pairing on start', () => {
  it('opens straight to a paired record whose key is still there', async () => {
    const { keys, aliases } = fakeKeys();
    aliases.add(KEY_ALIAS);
    const stored: DeviceRecord = {
      gateway: 'wss://100.64.0.7:8443',
      fingerprint256: 'AA:'.repeat(31) + 'AA',
      daemonName: 'Desktop',
      phoneName: 'Phone',
      keyAlias: KEY_ALIAS,
      keyBacking: 'hardware',
      publicKey: PUBLIC_KEY,
      pairedAt: NOW,
    };
    const { records } = fakeRecords(JSON.stringify(stored));
    assert.deepEqual(await restorePairing(records, keys), stored);
  });

  it('treats a key without a record as a pairing that never finished', async () => {
    const { keys, aliases } = fakeKeys();
    aliases.add(KEY_ALIAS);
    const { records } = fakeRecords();
    assert.equal(await restorePairing(records, keys), null);
    assert.equal(aliases.size, 0);
  });

  it('treats a record whose key is gone as not paired', async () => {
    const { keys } = fakeKeys();
    const { records, current } = fakeRecords(JSON.stringify({ gateway: 'x' }));
    assert.equal(await restorePairing(records, keys), null);
    assert.equal(current(), null);
  });

  it('treats an unreadable record as not paired', async () => {
    const { keys } = fakeKeys();
    const { records } = fakeRecords('{"gateway": 3');
    assert.equal(await restorePairing(records, keys), null);
  });
});
