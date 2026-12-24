import type { GatewayErrorKind } from '../gateway/errors';
import type { UnpairReason } from './session';

const PROBLEM: Record<GatewayErrorKind, string> = {
  transport: 'No connection to the desktop.',
  timeout: 'The desktop did not answer.',
  closed: 'The desktop closed the connection.',
  protocol: 'The desktop sent an unexpected reply.',
  rpc: 'The desktop returned an error.',
  certificate: 'The desktop certificate does not match.',
  keystore: 'The device key could not sign. Check the phone key store.',
};

const UNPAIRED: Record<UnpairReason, string> = {
  refused: 'This phone was unpaired on the desktop. Pair it again.',
  certificate: 'The desktop certificate changed. Pair it again.',
};

export function problemText(problem: GatewayErrorKind): string {
  return PROBLEM[problem];
}

export function unpairedText(reason: UnpairReason): string {
  return UNPAIRED[reason];
}
