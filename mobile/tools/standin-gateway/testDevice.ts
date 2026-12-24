import { generateKeyPairSync, sign } from 'node:crypto';

export type TestDevice = {
  publicKey: Uint8Array;
  sign(challenge: Uint8Array): Uint8Array;
};

export function createTestDevice(): TestDevice {
  const pair = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  return {
    publicKey: new Uint8Array(pair.publicKey.export({ type: 'spki', format: 'der' })),
    sign: (challenge) => new Uint8Array(sign('sha256', challenge, pair.privateKey)),
  };
}
