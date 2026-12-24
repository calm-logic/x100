import { hex } from '@scure/base';

const SIGN_IN = new TextEncoder().encode('x100 gateway sign-in\n');

export function signInMessage(fingerprint256: string, challenge: Uint8Array): Uint8Array {
  const certificate = hex.decode(fingerprint256.replace(/:/g, '').toLowerCase());
  return Uint8Array.of(...SIGN_IN, ...certificate, ...challenge);
}
