import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { GatewayError } from '../../src/gateway/errors';
import { FrameReader, MAX_MESSAGE_BYTES, OP, encodeFrame, type WsMessage } from '../../src/gateway/wsFrames';
import { acceptFor, readUpgradeResponse, upgradeRequest } from '../../src/gateway/wsHandshake';

const encoder = new TextEncoder();
const MASK = Uint8Array.from([0x11, 0x22, 0x33, 0x44]);

function readAll(chunks: Uint8Array[]): WsMessage[] {
  const reader = new FrameReader();
  return chunks.flatMap((chunk) => reader.push(chunk));
}

function rawFrame(first: number, payload: Uint8Array): Uint8Array {
  return Uint8Array.from([first, payload.length, ...payload]);
}

function assertProtocolError(run: () => unknown): void {
  assert.throws(run, (error: unknown) => error instanceof GatewayError && error.kind === 'protocol');
}

describe('websocket frames', () => {
  it('round-trips text at the 7-bit, 16-bit and 64-bit length boundaries', () => {
    for (const size of [0, 125, 126, 65535, 65536]) {
      const text = 'a'.repeat(size);
      assert.deepEqual(readAll([encodeFrame(OP.text, encoder.encode(text))]), [{ kind: 'text', text }]);
    }
  });

  it('parses a message near 1 MB with non-Latin text and emoji', () => {
    const text = 'ж📱'.repeat(170_000);
    const bytes = encoder.encode(text);
    assert.ok(bytes.length > 1_000_000 && bytes.length < MAX_MESSAGE_BYTES);
    assert.deepEqual(readAll([encodeFrame(OP.text, bytes)]), [{ kind: 'text', text }]);
  });

  it('assembles a frame that arrives one byte at a time', () => {
    const frame = encodeFrame(OP.text, encoder.encode('{"id":1}'));
    const chunks = Array.from(frame, (byte) => Uint8Array.of(byte));
    assert.deepEqual(readAll(chunks), [{ kind: 'text', text: '{"id":1}' }]);
  });

  it('joins fragments and delivers a ping that arrives in the middle', () => {
    const first = rawFrame(OP.text, encoder.encode('hel'));
    const middle = encodeFrame(OP.ping, encoder.encode('p'));
    const last = rawFrame(0x80 | OP.continuation, encoder.encode('lo'));
    assert.deepEqual(readAll([first, middle, last]), [
      { kind: 'ping', payload: encoder.encode('p') },
      { kind: 'text', text: 'hello' },
    ]);
  });

  it('reads a close frame with its code and reason', () => {
    const payload = Uint8Array.from([0x03, 0xe8, ...encoder.encode('bye')]);
    assert.deepEqual(readAll([encodeFrame(OP.close, payload)]), [{ kind: 'close', code: 1000, reason: 'bye' }]);
  });

  it('writes masked frames that unmask back to the payload', () => {
    const frame = encodeFrame(OP.text, encoder.encode('hi'), MASK);
    assert.equal(frame[1] & 0x80, 0x80);
    const unmasked = Uint8Array.from(frame.subarray(6), (byte, i) => byte ^ MASK[i & 3]);
    assert.equal(new TextDecoder().decode(unmasked), 'hi');
  });

  it('refuses a frame the gateway masked', () => {
    assertProtocolError(() => readAll([encodeFrame(OP.text, encoder.encode('x'), MASK)]));
  });

  it('refuses reserved bits, unknown opcodes and binary frames', () => {
    assertProtocolError(() => readAll([Uint8Array.from([0x91, 0x00])]));
    assertProtocolError(() => readAll([Uint8Array.from([0x83, 0x00])]));
    assertProtocolError(() => readAll([encodeFrame(OP.binary, Uint8Array.of(1))]));
  });

  it('refuses a continuation with no message and a new message during fragments', () => {
    assertProtocolError(() => readAll([rawFrame(0x80 | OP.continuation, encoder.encode('a'))]));
    assertProtocolError(() => readAll([rawFrame(OP.text, encoder.encode('a')), rawFrame(0x80 | OP.text, encoder.encode('b'))]));
  });

  it('refuses invalid UTF-8 in a text message', () => {
    assertProtocolError(() => readAll([rawFrame(0x80 | OP.text, Uint8Array.of(0xff, 0xfe))]));
  });

  it('refuses a frame declared larger than 8 MiB before reading its payload', () => {
    const header = Uint8Array.from([0x81, 127, 0, 0, 0, 0, 0, 0x90, 0, 0]);
    assertProtocolError(() => readAll([header]));
  });

  it('refuses a fragmented or oversized control frame', () => {
    assertProtocolError(() => readAll([Uint8Array.from([OP.ping, 1, 0x70])]));
    assertProtocolError(() => readAll([Uint8Array.from([0x80 | OP.ping, 126, 0, 126, ...new Uint8Array(126)])]));
  });

  it('refuses an encoded payload larger than 8 MiB', () => {
    assert.throws(() => encodeFrame(OP.text, new Uint8Array(MAX_MESSAGE_BYTES + 1)), GatewayError);
  });
});

describe('websocket handshake', () => {
  it('computes the RFC 6455 accept value', () => {
    assert.equal(acceptFor('dGhlIHNhbXBsZSBub25jZQ=='), 's3pPLMBiTxaQ9kYGzzhZRbK+xOo=');
  });

  it('builds an upgrade request with the key and version 13', () => {
    const text = new TextDecoder().decode(upgradeRequest('127.0.0.1', 8443, 'a2V5a2V5a2V5a2V5a2V5a2U='));
    assert.match(text, /^GET \/ HTTP\/1\.1\r\nHost: 127\.0\.0\.1:8443\r\n/);
    assert.match(text, /Sec-WebSocket-Key: a2V5a2V5a2V5a2V5a2V5a2U=\r\nSec-WebSocket-Version: 13\r\n\r\n$/);
  });

  it('waits for the full header, then reports the bytes it used', () => {
    const key = 'dGhlIHNhbXBsZSBub25jZQ==';
    const response = `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: ${acceptFor(key)}\r\n\r\n`;
    const bytes = encoder.encode(response + 'frames');
    assert.equal(readUpgradeResponse(bytes.subarray(0, 20), key), null);
    assert.equal(readUpgradeResponse(bytes, key), encoder.encode(response).length);
  });

  it('refuses a wrong accept value', () => {
    const response = encoder.encode('HTTP/1.1 101 Switching Protocols\r\nSec-WebSocket-Accept: wrong\r\n\r\n');
    assertProtocolError(() => readUpgradeResponse(response, 'dGhlIHNhbXBsZSBub25jZQ=='));
  });

  it('refuses a response that is not a protocol switch', () => {
    const response = encoder.encode('HTTP/1.1 404 Not Found\r\n\r\n');
    assertProtocolError(() => readUpgradeResponse(response, 'dGhlIHNhbXBsZSBub25jZQ=='));
  });

  it('refuses a header that never ends', () => {
    assertProtocolError(() => readUpgradeResponse(new Uint8Array(17 * 1024).fill(65), 'k'));
  });
});
