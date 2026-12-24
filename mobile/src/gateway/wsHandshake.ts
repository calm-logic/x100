import { sha1 } from '@noble/hashes/legacy.js';
import { base64 } from '@scure/base';
import { GatewayError } from './errors';

const ACCEPT_GUID = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11';
const MAX_RESPONSE_HEADER_BYTES = 16 * 1024;
const CR = 13;
const LF = 10;

function protocolError(detail: string): GatewayError {
  return new GatewayError('protocol', `websocket handshake: ${detail}`);
}

export function acceptFor(key: string): string {
  return base64.encode(sha1(new TextEncoder().encode(key + ACCEPT_GUID)));
}

export function newHandshakeKey(random: (length: number) => Uint8Array): string {
  return base64.encode(random(16));
}

export function upgradeRequest(host: string, port: number, key: string): Uint8Array {
  const text =
    `GET / HTTP/1.1\r\nHost: ${host}:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n` +
    `Sec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`;
  return new TextEncoder().encode(text);
}

function headerEnd(bytes: Uint8Array): number {
  for (let i = 0; i + 3 < bytes.length; i++) {
    if (bytes[i] === CR && bytes[i + 1] === LF && bytes[i + 2] === CR && bytes[i + 3] === LF) {
      return i;
    }
  }
  return -1;
}

function headerValue(lines: string[], name: string): string | undefined {
  for (const line of lines) {
    const colon = line.indexOf(':');
    if (colon > 0 && line.slice(0, colon).trim().toLowerCase() === name) {
      return line.slice(colon + 1).trim();
    }
  }
  return undefined;
}

export function readUpgradeResponse(bytes: Uint8Array, key: string): number | null {
  const end = headerEnd(bytes);
  if (end < 0) {
    if (bytes.length > MAX_RESPONSE_HEADER_BYTES) {
      throw protocolError('response header too large');
    }
    return null;
  }
  const lines = Array.from(bytes.subarray(0, end), (byte) => String.fromCharCode(byte)).join('').split('\r\n');
  if (!/^HTTP\/1\.1 101\b/.test(lines[0])) {
    throw protocolError(`gateway did not switch protocols: ${lines[0]}`);
  }
  if (headerValue(lines, 'sec-websocket-accept') !== acceptFor(key)) {
    throw protocolError('Sec-WebSocket-Accept does not match');
  }
  return end + 4;
}
