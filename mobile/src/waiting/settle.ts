import type { GatewayClient } from '../gateway/client';
import { toGatewayError, type GatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import { WRONG_STATE_CODE, type OfTask } from '../gateway/protocol';
import type { SettleRequest } from './items';

export const SETTLE_TIMEOUT_MS = 60_000;
export const MAX_NOTE_CHARS = 8_000;

async function failure(call: Promise<unknown>): Promise<GatewayError | null> {
  try {
    await call;
    return null;
  } catch (error) {
    return toGatewayError(error, 'protocol');
  }
}

export function settle(client: GatewayClient, { method, params }: SettleRequest): Promise<GatewayError | null> {
  return failure(client.call(method, params, SETTLE_TIMEOUT_MS));
}

export function sendBack(client: GatewayClient, merge: OfTask, note: string): Promise<GatewayError | null> {
  return failure(callMethod(client, 'merges.send_back', { ...merge, note }, SETTLE_TIMEOUT_MS));
}

export const NOT_WAITING = 'This is not waiting any more.';

export function settleProblem(error: GatewayError): string {
  if (error.code === WRONG_STATE_CODE) {
    return NOT_WAITING;
  }
  if (error.kind === 'rpc') {
    return `Not done: ${error.message}`;
  }
  return 'The desktop did not confirm it. Check whether it still waits before you try again.';
}
