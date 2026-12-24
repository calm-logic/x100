import { generateKeyPairSync, sign } from 'node:crypto';

export type TestDevice = {
  publicKey: Uint8Array;
  sign(message: Uint8Array): Uint8Array;
};

export function createTestDevice(): TestDevice {
  const pair = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  return {
    publicKey: new Uint8Array(pair.publicKey.export({ type: 'spki', format: 'der' })),
    sign: (message) => new Uint8Array(sign('sha256', message, pair.privateKey)),
  };
}
