import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { GatewayError } from '../../src/gateway/errors';
import { encodeRequest, parseIncoming } from '../../src/gateway/jsonRpc';

function assertProtocolError(text: string): void {
  assert.throws(() => parseIncoming(text), (error: unknown) => error instanceof GatewayError && error.kind === 'protocol');
}

describe('JSON-RPC messages', () => {
  it('parses a successful response', () => {
    assert.deepEqual(parseIncoming('{"jsonrpc":"2.0","id":3,"result":{"projects":[]}}'), {
      kind: 'response',
      id: 3,
      outcome: { ok: true, result: { projects: [] } },
    });
  });

  it('parses an error response with its code and data', () => {
    assert.deepEqual(parseIncoming('{"jsonrpc":"2.0","id":4,"error":{"code":-32001,"message":"refused"}}'), {
      kind: 'response',
      id: 4,
      outcome: { ok: false, error: { code: -32001, message: 'refused', data: undefined } },
    });
  });

  it('parses a notification with no id', () => {
    assert.deepEqual(parseIncoming('{"jsonrpc":"2.0","method":"events.event","params":{"seq":1}}'), {
      kind: 'notification',
      method: 'events.event',
      params: { seq: 1 },
    });
  });

  it('refuses text that is not JSON', () => {
    assertProtocolError('{not json');
  });

  it('refuses a message without jsonrpc 2.0', () => {
    assertProtocolError('{"id":1,"result":{}}');
    assertProtocolError('[1,2,3]');
  });

  it('refuses a response with both or neither of result and error', () => {
    assertProtocolError('{"jsonrpc":"2.0","id":1}');
    assertProtocolError('{"jsonrpc":"2.0","id":1,"result":{},"error":{"code":1,"message":"x"}}');
  });

  it('refuses a response id that is not an integer', () => {
    assertProtocolError('{"jsonrpc":"2.0","id":"1","result":{}}');
    assertProtocolError('{"jsonrpc":"2.0","id":null,"result":{}}');
  });

  it('refuses an error object without a code and a message', () => {
    assertProtocolError('{"jsonrpc":"2.0","id":1,"error":{"message":"x"}}');
  });

  it('encodes a request with its id, method and params', () => {
    assert.deepEqual(JSON.parse(encodeRequest(7, 'pair.redeem', { name: 'Ana 📱' })), {
      jsonrpc: '2.0',
      id: 7,
      method: 'pair.redeem',
      params: { name: 'Ana 📱' },
    });
  });
});
