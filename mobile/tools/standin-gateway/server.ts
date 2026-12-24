import { createPublicKey, randomBytes, verify, X509Certificate } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:https';
import { dirname } from 'node:path';
import { base64 } from '@scure/base';
import { generate } from 'selfsigned';
import { WebSocketServer, type RawData, type WebSocket } from 'ws';
import {
  INVALID_PARAMS_CODE,
  INVALID_REQUEST_CODE,
  METHOD_NOT_FOUND_CODE,
  PARSE_ERROR_CODE,
  PROTOCOL_VERSION,
  REFUSED_CODE,
  UNSUPPORTED_PROTOCOL_CODE,
  type ChallengeIssued,
  type PairingOffer,
  type RpcErrorBody,
  type Welcome,
} from '../../src/gateway/protocol';
import { signInMessage } from '../../src/gateway/signIn';
import { FIXTURE_EVENT, FIXTURE_PROJECTS, FIXTURE_SNAPSHOT } from './fixtures';

const PAIRING_TTL_MS = 2 * 60 * 1000;
const CHALLENGE_BYTES = 32;
const PAIRING_SECRET_BYTES = 32;
const MAX_MESSAGE_BYTES = 8 * 1024 * 1024;
const PRE_AUTH_METHODS = new Set(['hello', 'pair.redeem', 'auth.challenge', 'auth.prove']);
const BUILD = 'standin-gateway';
const FOLLOW_UPS = new Map<string, unknown[]>([
  ['events.subscribe', [{ jsonrpc: '2.0', method: 'events.event', params: FIXTURE_EVENT }]],
]);

export type Source = {
  publicBuild: string;
  welcome(): Welcome | Promise<Welcome>;
  methods: Record<string, () => unknown>;
  close(): void;
};

export type StandinOptions = {
  host: string;
  port: number;
  now: () => number;
  statePath?: string;
  advertise?: string;
  source?: Source;
};

export type PairedDevice = { name: string; key: string };

export type Standin = {
  url: string;
  fingerprint256: string;
  createPairing(): PairingOffer;
  devices(): PairedDevice[];
  unpairAll(): number;
  upgrades(): number;
  close(): Promise<void>;
};

type Identity = { key: string; cert: string };
type StoredState = Identity & { devices: PairedDevice[] };

class RpcFailure extends Error {
  constructor(
    readonly code: number,
    message: string,
    readonly data?: unknown,
  ) {
    super(message);
  }
}

const refused = () => new RpcFailure(REFUSED_CODE, 'refused');

type Session = {
  socket: WebSocket;
  signedIn: string | null;
  challenge: { key: string; bytes: Uint8Array } | null;
};

type Handler = (session: Session, params: Record<string, unknown>) => unknown;

function asRecord(value: unknown): Record<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) {
    throw new RpcFailure(INVALID_PARAMS_CODE, 'params must be an object');
  }
  return value as Record<string, unknown>;
}

function requireString(params: Record<string, unknown>, name: string): string {
  const value = params[name];
  if (typeof value !== 'string') {
    throw new RpcFailure(INVALID_PARAMS_CODE, `${name} must be a string`);
  }
  return value;
}

function isP256PublicKey(key: string): boolean {
  try {
    const publicKey = createPublicKey({ key: Buffer.from(base64.decode(key)), format: 'der', type: 'spki' });
    return publicKey.asymmetricKeyType === 'ec' && publicKey.asymmetricKeyDetails?.namedCurve === 'prime256v1';
  } catch {
    return false;
  }
}

function proofIsValid(key: string, message: Uint8Array, signature: string): boolean {
  try {
    const publicKey = createPublicKey({ key: Buffer.from(base64.decode(key)), format: 'der', type: 'spki' });
    return verify('sha256', message, publicKey, Buffer.from(base64.decode(signature)));
  } catch {
    return false;
  }
}

function readState(path: string): StoredState | null {
  if (!existsSync(path)) {
    return null;
  }
  const parsed = JSON.parse(readFileSync(path, 'utf8')) as Partial<StoredState>;
  if (typeof parsed.key !== 'string' || typeof parsed.cert !== 'string' || !Array.isArray(parsed.devices)) {
    throw new Error(`stand-in state file is not readable: ${path}`);
  }
  return { key: parsed.key, cert: parsed.cert, devices: parsed.devices };
}

function writeState(path: string, state: StoredState): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(state), { mode: 0o600 });
}

async function createIdentity(): Promise<Identity> {
  const pems = await generate([{ name: 'commonName', value: 'x100 stand-in gateway' }], { keyType: 'ec', curve: 'P-256', algorithm: 'sha256' });
  return { key: pems.private, cert: pems.cert };
}

function localWelcome(build: string): Welcome {
  return { build, pid: process.pid, protocol: PROTOCOL_VERSION, replacing: false };
}

const FIXTURE_SOURCE: Source = {
  publicBuild: BUILD,
  welcome: () => localWelcome(BUILD),
  methods: {
    'projects.list': () => ({ projects: FIXTURE_PROJECTS }),
    'events.subscribe': () => ({ snapshot: FIXTURE_SNAPSHOT, subscription: 1 }),
  },
  close: () => undefined,
};

export async function startStandin(options: StandinOptions): Promise<Standin> {
  const stored = options.statePath === undefined ? null : readState(options.statePath);
  const identity = stored ?? (await createIdentity());
  const fingerprint256 = new X509Certificate(identity.cert).fingerprint256;
  const pairings = new Map<string, number>();
  const devices = new Map<string, PairedDevice>((stored?.devices ?? []).map((device) => [device.key, device]));
  const sessions = new Set<Session>();
  let upgradeCount = 0;
  const source = options.source ?? FIXTURE_SOURCE;

  function save(): void {
    if (options.statePath !== undefined) {
      writeState(options.statePath, { ...identity, devices: [...devices.values()] });
    }
  }

  function consumePairing(secret: string): boolean {
    const expiresAt = pairings.get(secret);
    pairings.delete(secret);
    return expiresAt !== undefined && options.now() < expiresAt;
  }

  const handlers: Record<string, Handler> = {
    hello(session, params) {
      if (params.protocol !== PROTOCOL_VERSION) {
        throw new RpcFailure(UNSUPPORTED_PROTOCOL_CODE, 'unsupported_protocol', localWelcome(source.publicBuild));
      }
      return session.signedIn === null ? localWelcome(source.publicBuild) : source.welcome();
    },
    'pair.redeem'(_session, params) {
      const secret = requireString(params, 'secret');
      const name = requireString(params, 'name');
      const key = requireString(params, 'key');
      if (name.length === 0 || name.length > 100) {
        throw new RpcFailure(INVALID_PARAMS_CODE, 'name must be 1 to 100 characters');
      }
      if (!consumePairing(secret) || !isP256PublicKey(key)) {
        throw refused();
      }
      devices.set(key, { name, key });
      save();
      return {};
    },
    'auth.challenge'(session, params) {
      const key = requireString(params, 'key');
      const bytes = randomBytes(CHALLENGE_BYTES);
      session.challenge = { key, bytes };
      const issued: ChallengeIssued = { challenge: base64.encode(bytes) };
      return issued;
    },
    'auth.prove'(session, params) {
      const key = requireString(params, 'key');
      const signature = requireString(params, 'signature');
      const pending = session.challenge;
      session.challenge = null;
      const proven =
        pending !== null &&
        pending.key === key &&
        devices.has(key) &&
        proofIsValid(key, signInMessage(fingerprint256, pending.bytes), signature);
      if (!proven) {
        throw refused();
      }
      session.signedIn = key;
      return {};
    },
    ...source.methods,
  };

  function answer(session: Session, method: string, params: Record<string, unknown>): unknown {
    if (!PRE_AUTH_METHODS.has(method) && session.signedIn === null) {
      throw refused();
    }
    const handler = Object.hasOwn(handlers, method) ? handlers[method] : undefined;
    if (handler === undefined) {
      throw new RpcFailure(METHOD_NOT_FOUND_CODE, `method not found: ${method}`);
    }
    return handler(session, params);
  }

  function respond(session: Session, id: number | null, body: { result: unknown } | { error: RpcErrorBody }): void {
    session.socket.send(JSON.stringify({ jsonrpc: '2.0', id, ...body }));
  }

  function failure(error: unknown): RpcErrorBody {
    if (error instanceof RpcFailure) {
      return { code: error.code, message: error.message, data: error.data };
    }
    return { code: -32603, message: 'internal error' };
  }

  async function dispatch(session: Session, raw: RawData): Promise<void> {
    let request: unknown;
    try {
      request = JSON.parse(raw.toString('utf8'));
    } catch {
      respond(session, null, { error: { code: PARSE_ERROR_CODE, message: 'parse error' } });
      return;
    }
    const envelope = typeof request === 'object' && request !== null ? (request as Record<string, unknown>) : {};
    if (typeof envelope.id !== 'number' || typeof envelope.method !== 'string') {
      respond(session, null, { error: { code: INVALID_REQUEST_CODE, message: 'invalid request' } });
      return;
    }
    try {
      const params = asRecord(envelope.params ?? {});
      const result = await answer(session, envelope.method, params);
      respond(session, envelope.id, { result });
      for (const note of FOLLOW_UPS.get(envelope.method) ?? []) {
        session.socket.send(JSON.stringify(note));
      }
    } catch (error) {
      respond(session, envelope.id, { error: failure(error) });
    }
  }

  const server: Server = createServer({ key: identity.key, cert: identity.cert });
  server.on('upgrade', () => {
    upgradeCount++;
  });
  const wss = new WebSocketServer({ server, maxPayload: MAX_MESSAGE_BYTES });
  wss.on('connection', (socket) => {
    const session: Session = { socket, signedIn: null, challenge: null };
    sessions.add(session);
    socket.on('message', (raw, isBinary) => {
      if (isBinary) {
        socket.close(1003, 'binary frames are not used');
        return;
      }
      void dispatch(session, raw);
    });
    socket.on('close', () => sessions.delete(session));
  });

  await new Promise<void>((resolve) => server.listen(options.port, options.host, resolve));
  const address = server.address();
  const port = typeof address === 'object' && address !== null ? address.port : options.port;

  return {
    url: `wss://${options.advertise ?? options.host}:${port}`,
    fingerprint256,
    createPairing() {
      const secret = base64.encode(randomBytes(PAIRING_SECRET_BYTES));
      const expiresAt = options.now() + PAIRING_TTL_MS;
      pairings.set(secret, expiresAt);
      return { secret, expires_at: expiresAt };
    },
    devices: () => [...devices.values()],
    unpairAll() {
      const removed = devices.size;
      devices.clear();
      save();
      for (const session of sessions) {
        if (session.signedIn !== null) {
          session.socket.terminate();
        }
      }
      return removed;
    },
    upgrades: () => upgradeCount,
    close() {
      source.close();
      for (const session of sessions) {
        session.socket.terminate();
      }
      wss.close();
      return new Promise((resolve) => server.close(() => resolve()));
    },
  };
}
