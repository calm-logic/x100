import { GatewayError } from './errors';
import type { RpcErrorBody } from './protocol';

export type ResponseOutcome = { ok: true; result: unknown } | { ok: false; error: RpcErrorBody };
export type Response = { kind: 'response'; id: number; outcome: ResponseOutcome };
export type Notification = { method: string; params: unknown };
export type Incoming = Response | ({ kind: 'notification' } & Notification);

function protocolError(detail: string): GatewayError {
  return new GatewayError('protocol', `invalid message from gateway: ${detail}`);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function parseJson(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    throw protocolError('frame is not valid JSON');
  }
}

function parseErrorBody(value: unknown): RpcErrorBody {
  if (!isRecord(value) || typeof value.code !== 'number' || typeof value.message !== 'string') {
    throw protocolError('error object needs a numeric code and a message');
  }
  return { code: value.code, message: value.message, data: value.data };
}

function parseResponse(value: Record<string, unknown>): Incoming {
  if (typeof value.id !== 'number' || !Number.isInteger(value.id)) {
    throw protocolError('response id is not an integer');
  }
  const hasResult = 'result' in value;
  const hasError = 'error' in value;
  if (hasResult === hasError) {
    throw protocolError('response needs exactly one of result or error');
  }
  const outcome: ResponseOutcome = hasError
    ? { ok: false, error: parseErrorBody(value.error) }
    : { ok: true, result: value.result };
  return { kind: 'response', id: value.id, outcome };
}

export function parseIncoming(text: string): Incoming {
  const value = parseJson(text);
  if (!isRecord(value) || value.jsonrpc !== '2.0') {
    throw protocolError('not a JSON-RPC 2.0 message');
  }
  if ('id' in value) {
    return parseResponse(value);
  }
  if (typeof value.method !== 'string') {
    throw protocolError('message has neither an id nor a method');
  }
  return { kind: 'notification', method: value.method, params: value.params };
}

export function encodeRequest(id: number, method: string, params: unknown): string {
  return JSON.stringify({ jsonrpc: '2.0', id, method, params });
}
