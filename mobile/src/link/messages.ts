import type { GatewayErrorKind } from '../gateway/errors';
import type { UnpairReason } from './session';

const PROBLEM: Record<GatewayErrorKind, (computer: string) => string> = {
  transport: (computer) => `No connection to ${computer}.`,
  timeout: (computer) => `${computer} did not answer.`,
  closed: (computer) => `${computer} closed the connection.`,
  protocol: (computer) => `${computer} sent an unexpected reply.`,
  rpc: (computer) => `${computer} returned an error.`,
  certificate: (computer) => `The certificate of ${computer} does not match.`,
  keystore: () => 'The device key could not sign. Check the phone key store.',
};

const UNPAIRED: Record<UnpairReason, string> = {
  refused: 'This phone was unpaired on the desktop. Pair it again.',
  certificate: 'The desktop certificate changed. Pair it again.',
};

export function problemText(problem: GatewayErrorKind, computer: string | null): string {
  const text = PROBLEM[problem](computer ?? 'the desktop');
  return computer === null ? text[0].toUpperCase() + text.slice(1) : text;
}

export function unpairedText(reason: UnpairReason): string {
  return UNPAIRED[reason];
}
