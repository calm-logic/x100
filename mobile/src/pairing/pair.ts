import type { Endpoint, GatewayClient } from '../gateway/client';
import { GatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import { REFUSED_CODE } from '../gateway/protocol';
import type { PairingOffer } from './offer';
import { KEY_ALIAS, type DeviceKeys } from './keys';
import { saveRecord, type DeviceRecord, type RecordStore } from './store';

export type PairFailureKind = 'expired' | 'keystore' | 'fingerprint' | 'network' | 'refused' | 'failed' | 'storage';

export class PairingFailure extends Error {
  constructor(readonly kind: PairFailureKind) {
    super(kind);
    this.name = 'PairingFailure';
  }
}

export type PairDeps = {
  keys: DeviceKeys;
  records: RecordStore;
  connect: (endpoint: Endpoint) => Promise<GatewayClient>;
  now: () => number;
};

const NETWORK_KINDS = new Set(['timeout', 'transport', 'closed']);

function classify(error: unknown): PairingFailure {
  if (error instanceof PairingFailure) {
    return error;
  }
  if (error instanceof GatewayError) {
    if (error.kind === 'certificate') {
      return new PairingFailure('fingerprint');
    }
    if (error.kind === 'rpc' && error.code === REFUSED_CODE) {
      return new PairingFailure('refused');
    }
    if (NETWORK_KINDS.has(error.kind)) {
      return new PairingFailure('network');
    }
  }
  return new PairingFailure('failed');
}

async function redeem(offer: PairingOffer, phoneName: string, publicKey: string, connect: PairDeps['connect']): Promise<void> {
  const endpoint = { host: offer.host, port: offer.port, fingerprint256: offer.fingerprint256 };
  let client: GatewayClient;
  try {
    client = await connect(endpoint);
  } catch (error) {
    throw classify(error);
  }
  try {
    await callMethod(client, 'pair.redeem', { secret: offer.secret, name: phoneName, key: publicKey });
  } catch (error) {
    throw classify(error);
  } finally {
    client.close();
  }
}

async function discardKey(keys: DeviceKeys): Promise<void> {
  await keys.remove(KEY_ALIAS).catch(() => undefined);
}

export async function pairPhone(offer: PairingOffer, phoneName: string, deps: PairDeps): Promise<DeviceRecord> {
  if (offer.expiresAt <= deps.now()) {
    throw new PairingFailure('expired');
  }
  let created: Awaited<ReturnType<DeviceKeys['create']>>;
  try {
    created = await deps.keys.create(KEY_ALIAS);
  } catch {
    throw new PairingFailure('keystore');
  }
  try {
    await redeem(offer, phoneName, created.publicKey, deps.connect);
    const record: DeviceRecord = {
      gateway: offer.gateway,
      fingerprint256: offer.fingerprint256,
      daemonName: offer.daemonName,
      phoneName,
      keyAlias: KEY_ALIAS,
      keyBacking: created.hardware,
      publicKey: created.publicKey,
      pairedAt: deps.now(),
    };
    await saveRecord(deps.records, record).catch(() => {
      throw new PairingFailure('storage');
    });
    return record;
  } catch (error) {
    await discardKey(deps.keys);
    await deps.records.remove().catch(() => undefined);
    throw classify(error);
  }
}
