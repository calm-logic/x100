import type { GatewayClient } from './client';
import type { MethodName, Params, Result } from './protocol';

export function callMethod<M extends MethodName>(
  client: GatewayClient,
  method: M,
  params: Params<M>,
  timeoutMs?: number,
): Promise<Result<M>> {
  return client.call(method, params, timeoutMs) as Promise<Result<M>>;
}
