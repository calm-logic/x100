import { base64 } from '@scure/base';

export const PAIRING_PREFIX = 'x100://pair?';
const GATEWAY_PATTERN = /^wss:\/\/([^/:?#\s]+):(\d{1,5})$/;
const FINGERPRINT_PATTERN = /^([0-9A-F]{2}:){31}[0-9A-F]{2}$/i;
const EXPIRES_PATTERN = /^\d{1,15}$/;
const SECRET_BYTES = 32;
export const NAME_MAX_UNITS = 100;

export type PairingOffer = {
  gateway: string;
  host: string;
  port: number;
  fingerprint256: string;
  secret: string;
  expiresAt: number;
  daemonName: string;
};

export type PairingCodeProblem = 'not_x100' | 'incomplete' | 'malformed' | 'expired';

export class PairingCodeError extends Error {
  constructor(readonly problem: PairingCodeProblem) {
    super(problem);
    this.name = 'PairingCodeError';
  }
}

export type OfferFields = Omit<PairingOffer, 'host' | 'port'>;

export function encodePairingCode(offer: OfferFields): string {
  const parts: [string, string][] = [
    ['gateway', offer.gateway],
    ['fingerprint', offer.fingerprint256],
    ['secret', offer.secret],
    ['expires', String(offer.expiresAt)],
    ['name', offer.daemonName],
  ];
  return PAIRING_PREFIX + parts.map(([name, value]) => `${name}=${encodeURIComponent(value)}`).join('&');
}

function decodeValue(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    throw new PairingCodeError('malformed');
  }
}

function readFields(query: string): Map<string, string> {
  const fields = new Map<string, string>();
  for (const part of query.split('&')) {
    const equals = part.indexOf('=');
    if (equals <= 0) {
      throw new PairingCodeError('malformed');
    }
    const name = part.slice(0, equals);
    if (fields.has(name)) {
      throw new PairingCodeError('malformed');
    }
    fields.set(name, decodeValue(part.slice(equals + 1)));
  }
  return fields;
}

function required(fields: Map<string, string>, name: string): string {
  const value = fields.get(name);
  if (value === undefined || value.length === 0) {
    throw new PairingCodeError('incomplete');
  }
  return value;
}

export function parseGateway(gateway: string): { host: string; port: number } {
  const match = GATEWAY_PATTERN.exec(gateway);
  const port = match === null ? 0 : Number(match[2]);
  if (match === null || port < 1 || port > 65535) {
    throw new PairingCodeError('malformed');
  }
  return { host: match[1], port };
}

function parseSecret(secret: string): string {
  let bytes: Uint8Array;
  try {
    bytes = base64.decode(secret);
  } catch {
    throw new PairingCodeError('malformed');
  }
  if (bytes.length !== SECRET_BYTES) {
    throw new PairingCodeError('incomplete');
  }
  return secret;
}

function parseExpiry(expires: string, now: number): number {
  if (!EXPIRES_PATTERN.test(expires)) {
    throw new PairingCodeError('malformed');
  }
  const expiresAt = Number(expires);
  if (expiresAt <= now) {
    throw new PairingCodeError('expired');
  }
  return expiresAt;
}

export function parsePairingCode(text: string, now: number): PairingOffer {
  const code = text.trim();
  if (!code.startsWith(PAIRING_PREFIX)) {
    throw new PairingCodeError('not_x100');
  }
  const fields = readFields(code.slice(PAIRING_PREFIX.length));
  const gateway = required(fields, 'gateway');
  const { host, port } = parseGateway(gateway);
  const fingerprint256 = required(fields, 'fingerprint');
  if (!FINGERPRINT_PATTERN.test(fingerprint256)) {
    throw new PairingCodeError('malformed');
  }
  const secret = parseSecret(required(fields, 'secret'));
  const expiresAt = parseExpiry(required(fields, 'expires'), now);
  const daemonName = required(fields, 'name').trim();
  if (daemonName.length === 0 || daemonName.length > NAME_MAX_UNITS) {
    throw new PairingCodeError('malformed');
  }
  return { gateway, host, port, fingerprint256, secret, expiresAt, daemonName };
}
