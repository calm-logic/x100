import { GatewayError } from './errors';

export const MAX_MESSAGE_BYTES = 8 * 1024 * 1024;

export const OP = {
  continuation: 0x0,
  text: 0x1,
  binary: 0x2,
  close: 0x8,
  ping: 0x9,
  pong: 0xa,
} as const;

const KNOWN_OPCODES = new Set<number>([
  OP.continuation,
  OP.text,
  OP.binary,
  OP.close,
  OP.ping,
  OP.pong,
]);
const CONTROL_OPCODE_BIT = 0x08;
const MASK_BIT = 0x80;

export type WsMessage =
  | { kind: 'text'; text: string }
  | { kind: 'ping'; payload: Uint8Array }
  | { kind: 'pong' }
  | { kind: 'close'; code: number; reason: string };

type Frame = { fin: boolean; opcode: number; payload: Uint8Array; consumed: number };

function protocolError(detail: string): GatewayError {
  return new GatewayError('protocol', `websocket: ${detail}`);
}

function lengthField(length: number, maskBit: number): number[] {
  if (length < 126) {
    return [maskBit | length];
  }
  if (length < 0x10000) {
    return [maskBit | 126, length >>> 8, length & 0xff];
  }
  return [maskBit | 127, 0, 0, 0, 0, (length >>> 24) & 0xff, (length >>> 16) & 0xff, (length >>> 8) & 0xff, length & 0xff];
}

export function encodeFrame(opcode: number, payload: Uint8Array, mask?: Uint8Array): Uint8Array {
  if (payload.length > MAX_MESSAGE_BYTES) {
    throw protocolError('frame payload larger than 8 MiB');
  }
  const head = [0x80 | opcode, ...lengthField(payload.length, mask ? MASK_BIT : 0)];
  const maskBytes = mask ?? new Uint8Array(0);
  const frame = new Uint8Array(head.length + maskBytes.length + payload.length);
  frame.set(head, 0);
  frame.set(maskBytes, head.length);
  const body = frame.subarray(head.length + maskBytes.length);
  body.set(payload);
  if (mask) {
    for (let i = 0; i < body.length; i++) {
      body[i] ^= mask[i & 3];
    }
  }
  return frame;
}

function readLength(bytes: Uint8Array, short: number): { length: number; headerSize: number } | null {
  if (short < 126) {
    return { length: short, headerSize: 2 };
  }
  if (short === 126) {
    return bytes.length < 4 ? null : { length: (bytes[2] << 8) | bytes[3], headerSize: 4 };
  }
  if (bytes.length < 10) {
    return null;
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (view.getUint32(2) !== 0) {
    throw protocolError('frame larger than 4 GiB');
  }
  return { length: view.getUint32(6), headerSize: 10 };
}

function takeFrame(bytes: Uint8Array): Frame | null {
  if (bytes.length < 2) {
    return null;
  }
  const first = bytes[0];
  const second = bytes[1];
  const opcode = first & 0x0f;
  if (first & 0x70) {
    throw protocolError('reserved bits set');
  }
  if (!KNOWN_OPCODES.has(opcode)) {
    throw protocolError(`unknown opcode ${opcode}`);
  }
  if (second & MASK_BIT) {
    throw protocolError('gateway masked a frame');
  }
  const header = readLength(bytes, second & 0x7f);
  if (header === null) {
    return null;
  }
  if (header.length > MAX_MESSAGE_BYTES) {
    throw protocolError('frame larger than 8 MiB');
  }
  const fin = (first & 0x80) !== 0;
  if (opcode & CONTROL_OPCODE_BIT && (!fin || header.length > 125)) {
    throw protocolError('control frame is fragmented or longer than 125 bytes');
  }
  const end = header.headerSize + header.length;
  if (bytes.length < end) {
    return null;
  }
  return { fin, opcode, payload: bytes.subarray(header.headerSize, end), consumed: end };
}

function decodeUtf8(bytes: Uint8Array): string {
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    throw protocolError('text message is not valid UTF-8');
  }
}

function controlMessage(frame: Frame): WsMessage | null {
  if (frame.opcode === OP.ping) {
    return { kind: 'ping', payload: frame.payload.slice() };
  }
  if (frame.opcode === OP.pong) {
    return { kind: 'pong' };
  }
  if (frame.payload.length < 2) {
    return { kind: 'close', code: 1005, reason: '' };
  }
  const code = (frame.payload[0] << 8) | frame.payload[1];
  return { kind: 'close', code, reason: new TextDecoder().decode(frame.payload.subarray(2)) };
}

function concatBytes(parts: Uint8Array[]): Uint8Array {
  const total = parts.reduce((sum, part) => sum + part.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const part of parts) {
    out.set(part, offset);
    offset += part.length;
  }
  return out;
}

export class FrameReader {
  private buffered: Uint8Array = new Uint8Array(0);
  private fragments: Uint8Array[] = [];
  private fragmentedBytes = 0;
  private open = false;

  push(chunk: Uint8Array): WsMessage[] {
    this.buffered = concatBytes([this.buffered, chunk]);
    const messages: WsMessage[] = [];
    let frame = takeFrame(this.buffered);
    while (frame !== null) {
      this.buffered = this.buffered.subarray(frame.consumed);
      const message = this.assemble(frame);
      if (message !== null) {
        messages.push(message);
      }
      frame = takeFrame(this.buffered);
    }
    return messages;
  }

  private assemble(frame: Frame): WsMessage | null {
    if (frame.opcode & CONTROL_OPCODE_BIT) {
      return controlMessage(frame);
    }
    if (frame.opcode === OP.binary) {
      throw protocolError('binary frames are not used');
    }
    if (frame.opcode === OP.continuation && !this.open) {
      throw protocolError('continuation without a message');
    }
    if (frame.opcode === OP.text && this.open) {
      throw protocolError('new message started before the last one ended');
    }
    this.fragments.push(frame.payload);
    this.fragmentedBytes += frame.payload.length;
    if (this.fragmentedBytes > MAX_MESSAGE_BYTES) {
      throw protocolError('message larger than 8 MiB');
    }
    this.open = !frame.fin;
    if (this.open) {
      return null;
    }
    const text = decodeUtf8(concatBytes(this.fragments));
    this.fragments = [];
    this.fragmentedBytes = 0;
    return { kind: 'text', text };
  }
}
