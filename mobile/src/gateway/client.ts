import { base64 } from '@scure/base';
import { GatewayError, toGatewayError } from './errors';
import { encodeRequest, parseIncoming, type Notification, type ResponseOutcome } from './jsonRpc';
import { REFUSED_CODE, type ChallengeIssued } from './protocol';
import { signInMessage } from './signIn';
import type { ByteStream, Dialer, StreamEvents } from './transport';
import { FrameReader, OP, encodeFrame, type WsMessage } from './wsFrames';
import { newHandshakeKey, readUpgradeResponse, upgradeRequest } from './wsHandshake';

const CONNECT_TIMEOUT_MS = 10_000;
const CALL_TIMEOUT_MS = 15_000;
const CLOSE_NORMAL = new Uint8Array([0x03, 0xe8]);
const SHA256_FINGERPRINT = /^([0-9A-F]{2}:){31}[0-9A-F]{2}$/i;

export type Endpoint = { host: string; port: number; fingerprint256: string };

export type Status =
  | { state: 'connecting' }
  | { state: 'connected' }
  | { state: 'auth_failed'; reason: string }
  | { state: 'closed'; reason: string };

export type ClientOptions = {
  dial: Dialer;
  random: (length: number) => Uint8Array;
  connectTimeoutMs?: number;
  callTimeoutMs?: number;
};

export interface GatewayClient {
  readonly status: Status;
  onStatus(listener: (status: Status) => void): () => void;
  call(method: string, params: unknown, timeoutMs?: number): Promise<unknown>;
  subscribe(listener: (notification: Notification) => void): () => void;
  signIn(publicKey: Uint8Array, sign: (message: Uint8Array) => Promise<Uint8Array>): Promise<void>;
  close(): void;
}

type Pending = {
  resolve: (result: unknown) => void;
  reject: (error: GatewayError) => void;
  timer: ReturnType<typeof setTimeout>;
};

type Deferred<T> = { promise: Promise<T>; resolve: (value: T) => void; reject: (error: GatewayError) => void };

function deferred<T>(): Deferred<T> {
  let resolve: (value: T) => void = () => undefined;
  let reject: (error: GatewayError) => void = () => undefined;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

function normalizeFingerprint(fingerprint: string): string {
  return fingerprint.replace(/:/g, '').toUpperCase();
}

function concat(a: Uint8Array, b: Uint8Array): Uint8Array {
  const out = new Uint8Array(a.length + b.length);
  out.set(a, 0);
  out.set(b, a.length);
  return out;
}

function pinMatches(presented: string | null, pinned: string): boolean {
  return presented !== null && normalizeFingerprint(presented) === normalizeFingerprint(pinned);
}

function isRefusal(error: unknown): boolean {
  return error instanceof GatewayError && error.kind === 'rpc' && error.code === REFUSED_CODE;
}

class Connection implements GatewayClient {
  private stream: ByteStream | null = null;
  private current: Status = { state: 'connecting' };
  private terminal = false;
  private key = '';
  private handshake: Uint8Array = new Uint8Array(0);
  private pinned = false;
  private upgraded = false;
  private readonly frames = new FrameReader();
  private readonly pending = new Map<number, Pending>();
  private readonly abandoned = new Set<number>();
  private nextId = 1;
  private readonly subscribers = new Set<(notification: Notification) => void>();
  private readonly statusListeners = new Set<(status: Status) => void>();
  readonly ready = deferred<void>();

  constructor(
    private readonly endpoint: Endpoint,
    private readonly options: ClientOptions,
  ) {
    this.ready.promise.catch(() => undefined);
  }

  get status(): Status {
    return this.current;
  }

  onStatus(listener: (status: Status) => void): () => void {
    this.statusListeners.add(listener);
    return () => this.statusListeners.delete(listener);
  }

  subscribe(listener: (notification: Notification) => void): () => void {
    this.subscribers.add(listener);
    return () => this.subscribers.delete(listener);
  }

  call(method: string, params: unknown, timeoutMs = this.options.callTimeoutMs ?? CALL_TIMEOUT_MS): Promise<unknown> {
    if (this.terminal) {
      return Promise.reject(new GatewayError('closed', `not connected: ${this.endReason()}`));
    }
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => this.timeOut(id, method, timeoutMs), timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      this.sendFrame(OP.text, new TextEncoder().encode(encodeRequest(id, method, params)));
    });
  }

  async signIn(publicKey: Uint8Array, sign: (message: Uint8Array) => Promise<Uint8Array>): Promise<void> {
    const key = base64.encode(publicKey);
    const issued = (await this.call('auth.challenge', { key })) as ChallengeIssued;
    const signature = await sign(signInMessage(this.endpoint.fingerprint256, base64.decode(issued.challenge)));
    try {
      await this.call('auth.prove', { key, signature: base64.encode(signature) });
    } catch (error) {
      if (isRefusal(error)) {
        this.end(toGatewayError(error, 'rpc'), { state: 'auth_failed', reason: 'refused by gateway' });
      }
      throw error;
    }
  }

  close(): void {
    if (this.terminal) {
      return;
    }
    if (this.upgraded) {
      this.sendFrame(OP.close, CLOSE_NORMAL);
    }
    this.end(new GatewayError('closed', 'closed by this app'), { state: 'closed', reason: 'closed by this app' });
  }

  async start(): Promise<void> {
    try {
      const stream = await this.options.dial(this.endpoint.host, this.endpoint.port, this.events());
      this.stream = stream;
      if (this.terminal) {
        stream.close();
        return;
      }
      await this.attach(stream);
    } catch (error) {
      this.end(toGatewayError(error, 'transport'));
    }
  }

  abort(error: GatewayError): void {
    this.end(error);
  }

  private endReason(): string {
    return 'reason' in this.current ? this.current.reason : 'connection ended';
  }

  private timeOut(id: number, method: string, timeoutMs: number): void {
    const pending = this.pending.get(id);
    if (pending === undefined) {
      return;
    }
    this.pending.delete(id);
    this.abandoned.add(id);
    pending.reject(new GatewayError('timeout', `${method} timed out after ${timeoutMs} ms`));
  }

  private events(): StreamEvents {
    return {
      onData: (bytes) => this.receive(bytes),
      onClose: (reason) => this.end(new GatewayError('closed', `connection closed: ${reason}`)),
    };
  }

  private async attach(stream: ByteStream): Promise<void> {
    const presented = await stream.peerCertificateSha256();
    if (this.terminal) {
      return;
    }
    if (!pinMatches(presented, this.endpoint.fingerprint256)) {
      throw new GatewayError('certificate', 'gateway certificate does not match the pinned fingerprint');
    }
    this.pinned = true;
    this.key = newHandshakeKey(this.options.random);
    stream.write(upgradeRequest(this.endpoint.host, this.endpoint.port, this.key));
  }

  private receive(bytes: Uint8Array): void {
    if (this.terminal) {
      return;
    }
    if (!this.pinned) {
      this.end(new GatewayError('certificate', 'gateway sent data before its certificate was checked'));
      return;
    }
    try {
      if (this.upgraded) {
        this.deliver(bytes);
        return;
      }
      this.receiveUpgrade(bytes);
    } catch (error) {
      this.end(toGatewayError(error, 'protocol'));
    }
  }

  private receiveUpgrade(bytes: Uint8Array): void {
    this.handshake = concat(this.handshake, bytes);
    const consumed = readUpgradeResponse(this.handshake, this.key);
    if (consumed === null) {
      return;
    }
    this.upgraded = true;
    const rest = this.handshake.subarray(consumed);
    this.handshake = new Uint8Array(0);
    this.setStatus({ state: 'connected' });
    this.ready.resolve();
    this.deliver(rest);
  }

  private deliver(bytes: Uint8Array): void {
    for (const message of this.frames.push(bytes)) {
      if (this.terminal) {
        return;
      }
      this.handle(message);
    }
  }

  private handle(message: WsMessage): void {
    if (message.kind === 'text') {
      this.handleText(message.text);
    } else if (message.kind === 'ping') {
      this.sendFrame(OP.pong, message.payload);
    } else if (message.kind === 'close') {
      this.sendFrame(OP.close, CLOSE_NORMAL);
      this.end(new GatewayError('closed', `gateway closed the connection (${message.code}${message.reason ? `: ${message.reason}` : ''})`));
    }
  }

  private handleText(text: string): void {
    const incoming = parseIncoming(text);
    if (incoming.kind === 'notification') {
      for (const listener of this.subscribers) {
        listener({ method: incoming.method, params: incoming.params });
      }
      return;
    }
    this.settle(incoming.id, incoming.outcome);
  }

  private settle(id: number, outcome: ResponseOutcome): void {
    const pending = this.pending.get(id);
    if (pending === undefined) {
      this.unmatched(id);
      return;
    }
    this.pending.delete(id);
    clearTimeout(pending.timer);
    if (outcome.ok) {
      pending.resolve(outcome.result);
      return;
    }
    pending.reject(new GatewayError('rpc', outcome.error.message, outcome.error.code, outcome.error.data));
  }

  private unmatched(id: number): void {
    if (this.abandoned.delete(id)) {
      return;
    }
    throw new GatewayError('protocol', `invalid message from gateway: response for unknown id ${id}`);
  }

  private sendFrame(opcode: number, payload: Uint8Array): void {
    try {
      if (this.stream === null) {
        throw new Error('no stream');
      }
      this.stream.write(encodeFrame(opcode, payload, this.options.random(4)));
    } catch (error) {
      this.end(toGatewayError(error, 'transport'));
    }
  }

  private setStatus(status: Status): void {
    this.current = status;
    for (const listener of this.statusListeners) {
      listener(status);
    }
  }

  private end(error: GatewayError, status: Status = { state: 'closed', reason: error.message }): void {
    if (this.terminal) {
      return;
    }
    this.terminal = true;
    this.setStatus(status);
    this.stream?.close();
    this.ready.reject(error);
    for (const pending of this.pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(error);
    }
    this.pending.clear();
  }
}

export async function connect(endpoint: Endpoint, options: ClientOptions): Promise<GatewayClient> {
  if (!SHA256_FINGERPRINT.test(endpoint.fingerprint256)) {
    throw new GatewayError('certificate', 'pinned fingerprint is not a SHA-256 fingerprint');
  }
  const connection = new Connection(endpoint, options);
  const timer = setTimeout(
    () => connection.abort(new GatewayError('timeout', 'connect timed out')),
    options.connectTimeoutMs ?? CONNECT_TIMEOUT_MS,
  );
  void connection.start();
  try {
    await connection.ready.promise;
    return connection;
  } finally {
    clearTimeout(timer);
  }
}
