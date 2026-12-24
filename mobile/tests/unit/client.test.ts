import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { connect, type Endpoint, type GatewayClient, type Status } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import type { Dialer, StreamEvents } from '../../src/gateway/transport';
import { OP, encodeFrame } from '../../src/gateway/wsFrames';
import { acceptFor } from '../../src/gateway/wsHandshake';

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const PINNED = `AB:${'CD:'.repeat(30)}EF`;
const OTHER = `12:${'34:'.repeat(30)}56`;
const endpoint: Endpoint = { host: '127.0.0.1', port: 8443, fingerprint256: PINNED };
const random = (length: number) => Uint8Array.from({ length }, (_, i) => (i * 37 + 11) & 0xff);

type Request = { id: number; method: string; params: unknown };

class FakeGateway {
  readonly writes: Uint8Array[] = [];
  readonly requests: Request[] = [];
  readonly closeFrames: number[] = [];
  silentHandshake = false;
  stalledCertificate = false;
  closeCalls = 0;
  preemptiveUpgrade = false;
  dialFails = false;
  onRequest: (request: Request) => void = () => undefined;
  private events: StreamEvents | null = null;
  private key = '';
  private upgraded = false;

  constructor(private readonly presented: string | null = PINNED) {}

  dialer: Dialer = async (_host, _port, events) => {
    if (this.dialFails) {
      throw new Error('no route to host');
    }
    this.events = events;
    if (this.preemptiveUpgrade) {
      events.onData(upgradeResponse(acceptFor('')));
    }
    return {
      write: (bytes) => this.receive(bytes),
      close: () => {
        this.closeCalls++;
      },
      peerCertificateSha256: () => (this.stalledCertificate ? new Promise<string | null>(() => undefined) : Promise.resolve(this.presented)),
    };
  };

  send(text: string): void {
    this.events?.onData(encodeFrame(OP.text, encoder.encode(text)));
  }

  sendRaw(bytes: Uint8Array): void {
    this.events?.onData(bytes);
  }

  drop(reason: string): void {
    this.events?.onClose(reason);
  }

  private receive(bytes: Uint8Array): void {
    this.writes.push(bytes);
    if (!this.upgraded) {
      this.upgrade(decoder.decode(bytes));
      return;
    }
    const { opcode, payload } = unmaskFrame(bytes);
    if (opcode === OP.close) {
      this.closeFrames.push(1);
      return;
    }
    const request = JSON.parse(decoder.decode(payload)) as Request;
    this.requests.push(request);
    this.onRequest(request);
  }

  private upgrade(text: string): void {
    if (this.silentHandshake) {
      return;
    }
    this.key = /Sec-WebSocket-Key: (.+)\r\n/.exec(text)?.[1] ?? '';
    this.upgraded = true;
    this.events?.onData(upgradeResponse(acceptFor(this.key)));
  }
}

function upgradeResponse(accept: string): Uint8Array {
  return encoder.encode(
    `HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
  );
}

function unmaskFrame(bytes: Uint8Array): { opcode: number; payload: Uint8Array } {
  const length = bytes[1] & 0x7f;
  const mask = bytes.subarray(2, 6);
  const payload = Uint8Array.from(bytes.subarray(6, 6 + length), (byte, i) => byte ^ mask[i & 3]);
  return { opcode: bytes[0] & 0x0f, payload };
}

async function open(gateway: FakeGateway, options: { callTimeoutMs?: number; connectTimeoutMs?: number } = {}): Promise<GatewayClient> {
  return connect(endpoint, { dial: gateway.dialer, random, ...options });
}

function respond(gateway: FakeGateway, id: number, result: unknown): void {
  gateway.send(JSON.stringify({ jsonrpc: '2.0', id, result }));
}

async function rejection(promise: Promise<unknown>): Promise<GatewayError> {
  try {
    await promise;
  } catch (error) {
    assert.ok(error instanceof GatewayError, `expected GatewayError, got ${String(error)}`);
    return error;
  }
  assert.fail('expected the promise to reject');
}

describe('gateway client: pinning and connect', () => {
  it('refuses a certificate that does not match, before any frame is sent', async () => {
    const gateway = new FakeGateway(OTHER);
    const error = await rejection(open(gateway));
    assert.equal(error.kind, 'certificate');
    assert.equal(gateway.writes.length, 0);
  });

  it('refuses when the gateway presents no certificate', async () => {
    const gateway = new FakeGateway(null);
    const error = await rejection(open(gateway));
    assert.equal(error.kind, 'certificate');
    assert.equal(gateway.writes.length, 0);
  });

  it('fails a peer that sends a 101 before the pin is checked, and writes nothing to it', async () => {
    const gateway = new FakeGateway(OTHER);
    gateway.preemptiveUpgrade = true;
    const error = await rejection(open(gateway));
    assert.equal(error.kind, 'certificate');
    assert.equal(gateway.writes.length, 0);
  });

  it('closes the dialed socket when connect times out while the certificate is still pending', async () => {
    const gateway = new FakeGateway();
    gateway.stalledCertificate = true;
    const error = await rejection(open(gateway, { connectTimeoutMs: 50 }));
    assert.equal(error.kind, 'timeout');
    assert.equal(gateway.closeCalls, 1);
    assert.equal(gateway.writes.length, 0);
  });

  it('refuses a pinned value that is not a SHA-256 fingerprint', async () => {
    const gateway = new FakeGateway();
    const error = await rejection(connect({ ...endpoint, fingerprint256: 'AB' }, { dial: gateway.dialer, random }));
    assert.equal(error.kind, 'certificate');
    assert.equal(gateway.writes.length, 0);
  });

  it('connects after the pin matches and reports connected', async () => {
    const gateway = new FakeGateway();
    const client = await open(gateway);
    assert.deepEqual(client.status, { state: 'connected' });
    assert.match(decoder.decode(gateway.writes[0]), /^GET \/ HTTP\/1\.1\r\n/);
  });

  it('fails a connect whose handshake never completes, with a timeout', async () => {
    const gateway = new FakeGateway();
    gateway.silentHandshake = true;
    const error = await rejection(open(gateway, { connectTimeoutMs: 20 }));
    assert.equal(error.kind, 'timeout');
  });

  it('reports a dial failure as a transport error', async () => {
    const gateway = new FakeGateway();
    gateway.dialFails = true;
    const error = await rejection(open(gateway));
    assert.equal(error.kind, 'transport');
    assert.match(error.message, /no route to host/);
  });
});

describe('gateway client: calls and matching', () => {
  it('resolves a call with the result for its id', async () => {
    const gateway = new FakeGateway();
    gateway.onRequest = (request) => respond(gateway, request.id, { method: request.method });
    const client = await open(gateway);
    assert.deepEqual(await client.call('projects.list', {}), { method: 'projects.list' });
  });

  it('turns a JSON-RPC error into an rpc error with its code', async () => {
    const gateway = new FakeGateway();
    gateway.onRequest = (request) =>
      gateway.send(JSON.stringify({ jsonrpc: '2.0', id: request.id, error: { code: -32001, message: 'refused' } }));
    const client = await open(gateway);
    const error = await rejection(client.call('projects.list', {}));
    assert.equal(error.kind, 'rpc');
    assert.equal(error.code, -32001);
    assert.equal(error.message, 'refused');
    assert.deepEqual(client.status, { state: 'connected' });
  });

  it('matches concurrent calls to their own results', async () => {
    const gateway = new FakeGateway();
    const client = await open(gateway);
    const first = client.call('a', {});
    const second = client.call('b', {});
    gateway.onRequest = () => undefined;
    respond(gateway, 2, 'second');
    respond(gateway, 1, 'first');
    assert.deepEqual(await Promise.all([first, second]), ['first', 'second']);
  });

  it('fails the call with a clear error when a frame is not valid JSON', async () => {
    const gateway = new FakeGateway();
    gateway.onRequest = () => gateway.send('{not json');
    const client = await open(gateway);
    const error = await rejection(client.call('projects.list', {}));
    assert.equal(error.kind, 'protocol');
    assert.match(error.message, /not valid JSON/);
    assert.equal(client.status.state, 'closed');
  });

  it('closes with a clear error when a response carries an unknown id', async () => {
    const gateway = new FakeGateway();
    gateway.onRequest = (request) => respond(gateway, request.id + 500, {});
    const client = await open(gateway);
    const error = await rejection(client.call('projects.list', {}));
    assert.equal(error.kind, 'protocol');
    assert.match(error.message, /unknown id/);
    assert.match(JSON.stringify(client.status), /unknown id/);
  });

  it('fails a pending call with the closed reason when the gateway drops mid-call', async () => {
    const gateway = new FakeGateway();
    gateway.onRequest = () => gateway.drop('server restarted');
    const client = await open(gateway);
    const error = await rejection(client.call('projects.list', {}));
    assert.equal(error.kind, 'closed');
    assert.match(error.message, /server restarted/);
    assert.deepEqual(client.status, { state: 'closed', reason: 'connection closed: server restarted' });
  });

  it('times out a call with no answer and ignores the answer that comes late', async () => {
    const gateway = new FakeGateway();
    const client = await open(gateway, { callTimeoutMs: 20 });
    const first = client.call('projects.list', {});
    const error = await rejection(first);
    assert.equal(error.kind, 'timeout');
    respond(gateway, gateway.requests[0].id, {});
    assert.deepEqual(client.status, { state: 'connected' });
    gateway.onRequest = (request) => respond(gateway, request.id, 'after');
    assert.equal(await client.call('projects.list', {}), 'after');
  });

  it('rejects a call made after the connection closed, at once', async () => {
    const gateway = new FakeGateway();
    const client = await open(gateway);
    gateway.drop('network lost');
    const error = await rejection(client.call('projects.list', {}));
    assert.equal(error.kind, 'closed');
    assert.match(error.message, /network lost/);
  });

  it('reports each status change to listeners', async () => {
    const gateway = new FakeGateway();
    const client = await open(gateway);
    const seen: Status[] = [];
    client.onStatus((status) => seen.push(status));
    gateway.drop('gone');
    assert.deepEqual(seen, [{ state: 'closed', reason: 'connection closed: gone' }]);
  });
});

describe('gateway client: notifications, sizes and close', () => {
  it('delivers a notification of about 1 MB whole to subscribers', async () => {
    const gateway = new FakeGateway();
    const client = await open(gateway);
    const text = 'ж📱'.repeat(170_000);
    let received: unknown = null;
    client.subscribe((notification) => {
      received = notification.params;
    });
    gateway.send(JSON.stringify({ jsonrpc: '2.0', method: 'events.event', params: { text } }));
    assert.deepEqual(received, { text });
  });

  it('sends a close frame and reports closed by this app', async () => {
    const gateway = new FakeGateway();
    const client = await open(gateway);
    client.close();
    assert.deepEqual(client.status, { state: 'closed', reason: 'closed by this app' });
    assert.equal(gateway.writes.length, 2);
  });

  it('reports auth_failed when the gateway refuses the proof', async () => {
    const gateway = new FakeGateway();
    gateway.onRequest = (request) => {
      if (request.method === 'auth.challenge') {
        respond(gateway, request.id, { challenge: 'Y2hhbGxlbmdl' });
        return;
      }
      gateway.send(JSON.stringify({ jsonrpc: '2.0', id: request.id, error: { code: -32001, message: 'refused' } }));
    };
    const client = await open(gateway);
    await assert.rejects(client.signIn(Uint8Array.of(1, 2, 3), async () => Uint8Array.of(9)));
    assert.deepEqual(client.status, { state: 'auth_failed', reason: 'refused by gateway' });
  });

  it('signs the pinned certificate with the challenge and stays connected when the proof is accepted', async () => {
    const gateway = new FakeGateway();
    const proofs: unknown[] = [];
    gateway.onRequest = (request) => {
      if (request.method === 'auth.challenge') {
        respond(gateway, request.id, { challenge: 'Y2hhbGxlbmdl' });
        return;
      }
      proofs.push(request.params);
      respond(gateway, request.id, {});
    };
    const client = await open(gateway);
    const signed: Uint8Array[] = [];
    await client.signIn(Uint8Array.of(1, 2, 3), async (message) => {
      signed.push(message);
      return Uint8Array.of(9);
    });
    const certificate = [0xab, ...Array<number>(30).fill(0xcd), 0xef];
    assert.deepEqual(signed, [Uint8Array.of(...encoder.encode('x100 gateway sign-in\n'), ...certificate, ...encoder.encode('challenge'))]);
    assert.deepEqual(proofs, [{ key: 'AQID', signature: 'CQ==' }]);
    assert.deepEqual(client.status, { state: 'connected' });
  });
});
