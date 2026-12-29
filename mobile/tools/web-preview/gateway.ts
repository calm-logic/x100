import { base64 } from '@scure/base';
import type { Endpoint, GatewayClient, Status } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import type { Notification } from '../../src/gateway/jsonRpc';
import { REFUSED_CODE, type Project } from '../../src/gateway/protocol';
import { signInMessage } from '../../src/gateway/signIn';
import { PreviewDaemon } from './daemon';
import { previewParam } from './query';
import { PreviewWaiting } from './waiting';
import { MAC, MAC_PROJECTS, PROJECTS } from './world';

const STEP_MS = Number(previewParam('step', '250'));
const METHOD_NOT_FOUND_CODE = -32601;

type Exchange = (method: string, params: unknown) => Promise<unknown>;
type Waiter = { resolve: (value: unknown) => void; reject: (error: GatewayError) => void };

const delay = (ms: number) => new Promise((done) => setTimeout(done, ms));

function refusal(): GatewayError {
  return new GatewayError('rpc', 'refused', REFUSED_CODE);
}

class PreviewClient implements GatewayClient {
  private state: Status = { state: 'connected' };
  private readonly listeners = new Set<(status: Status) => void>();
  private readonly subscribers = new Set<(notification: Notification) => void>();

  constructor(
    private readonly fingerprint256: string,
    private readonly exchange: Exchange,
    private readonly closeTransport: () => void,
  ) {}

  get status(): Status {
    return this.state;
  }

  onStatus(listener: (status: Status) => void): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  subscribe(listener: (notification: Notification) => void): () => void {
    this.subscribers.add(listener);
    return () => {
      this.subscribers.delete(listener);
    };
  }

  notify(notification: Notification): void {
    for (const listener of this.subscribers) {
      listener(notification);
    }
  }

  call(method: string, params: unknown): Promise<unknown> {
    return this.exchange(method, params);
  }

  async signIn(publicKey: Uint8Array, sign: (message: Uint8Array) => Promise<Uint8Array>): Promise<void> {
    const key = base64.encode(publicKey);
    const issued = (await this.call('auth.challenge', { key })) as { challenge: string };
    const signature = await sign(signInMessage(this.fingerprint256, base64.decode(issued.challenge)));
    try {
      await this.call('auth.prove', { key, signature: base64.encode(signature) });
    } catch (error) {
      if (error instanceof GatewayError && error.code === REFUSED_CODE) {
        this.set({ state: 'auth_failed', reason: 'refused by gateway' });
      }
      throw error;
    }
  }

  end(reason: string): void {
    this.set({ state: 'closed', reason });
  }

  close(): void {
    this.closeTransport();
    this.end('closed by this app');
  }

  private set(next: Status): void {
    this.state = next;
    for (const listener of this.listeners) {
      listener(next);
    }
  }
}

function previewProject(index: number, name: string): Project {
  return {
    agents: index % 3,
    archived: false,
    dir: `/fixture/project-${index}`,
    live: index % 3 === 0,
    name,
    project: `prj_${String(index + 1).padStart(26, '0')}`,
  };
}

const UNICODE_NAMES = ['Проект Аргон 📱', '项目 北京 🚀', 'مشروع الفجر', 'プロジェクト 🌸', 'Projet café ✅'];

function previewProjects(variant: string): Project[] {
  if (variant === 'zero') {
    return [];
  }
  if (variant === 'one') {
    return [PROJECTS[0]];
  }
  if (variant === 'many') {
    return Array.from({ length: 200 }, (_, index) => previewProject(index, `[fixture] Project ${index + 1}`));
  }
  if (variant === 'long') {
    return [previewProject(0, `[fixture] ${'Long name, no break '.repeat(20)}`.slice(0, 300))];
  }
  if (variant === 'unicode') {
    return UNICODE_NAMES.map((name, index) => previewProject(index, name));
  }
  return PROJECTS;
}

const FLAP_DROP_MS = 2000;
let flapListed = false;

function simulated(fingerprint256: string, net: string, variant: string): PreviewClient {
  const onMac = fingerprint256 === MAC.fingerprint;
  const daemon = new PreviewDaemon(previewParam('chat', 'fixture'), (notification) => client.notify(notification));
  const waiting = new PreviewWaiting(onMac ? 'mac' : previewParam('waiting', 'fixture'));
  const client: PreviewClient = new PreviewClient(fingerprint256, async (method, params) => {
    if (previewParam('calls', '0') === '1') {
      console.log(`CALL ${method}`);
    }
    await delay(STEP_MS);
    if (method === 'pair.redeem' && net === 'refused') {
      throw refusal();
    }
    if (method === 'auth.prove' && net === 'refused') {
      throw refusal();
    }
    if (method === 'auth.challenge') {
      return { challenge: base64.encode(crypto.getRandomValues(new Uint8Array(32))) };
    }
    if (method === 'auth.prove' || method === 'pair.redeem') {
      return {};
    }
    if (method === 'hello') {
      return { build: 'standin-gateway', pid: 0, protocol: 3, replacing: false };
    }
    if (method === 'projects.list') {
      if (net === 'drop') {
        client.end('socket closed');
        throw new GatewayError('closed', 'connection closed');
      }
      if (net === 'flap') {
        flapListed = true;
        setTimeout(() => client.end('socket closed'), FLAP_DROP_MS);
      }
      return { projects: waiting.counted([...daemon.created, ...(onMac ? MAC_PROJECTS : previewProjects(variant))]) };
    }
    if (method === 'computers.list') {
      return { name: 'desk', computers: previewParam('mac', '') === '' ? [] : [MAC] };
    }
    const answer = daemon.answer(method, params) ?? waiting.answer(method, params);
    if (answer !== null) {
      return answer;
    }
    throw new GatewayError('rpc', `method not found: ${method}`, METHOD_NOT_FOUND_CODE);
  }, () => undefined);
  return client;
}

function liveConnect(endpoint: Endpoint): Promise<GatewayClient> {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(`wss://${endpoint.host}:${endpoint.port}`);
    const pending = new Map<number, Waiter>();
    let nextId = 1;
    const exchange: Exchange = (method, params) =>
      new Promise((done, fail) => {
        if (socket.readyState !== WebSocket.OPEN) {
          fail(new GatewayError('closed', 'not connected'));
          return;
        }
        const id = nextId++;
        pending.set(id, { resolve: done, reject: fail });
        socket.send(JSON.stringify({ jsonrpc: '2.0', id, method, params }));
      });
    const client = new PreviewClient(endpoint.fingerprint256, exchange, () => socket.close());
    socket.onerror = () => reject(new GatewayError('transport', 'connection failed'));
    socket.onopen = () => resolve(client);
    socket.onclose = () => {
      for (const waiter of pending.values()) {
        waiter.reject(new GatewayError('closed', 'connection closed'));
      }
      pending.clear();
      client.end('connection closed');
    };
    socket.onmessage = (event: MessageEvent<string>) => {
      const message = JSON.parse(event.data) as Notification & { id?: number; result?: unknown; error?: { code: number; message: string } };
      if (message.id === undefined) {
        client.notify(message);
        return;
      }
      const waiter = pending.get(message.id);
      pending.delete(message.id);
      if (message.error !== undefined) {
        waiter?.reject(new GatewayError('rpc', message.error.message, message.error.code));
      } else {
        waiter?.resolve(message.result);
      }
    };
  });
}

export async function connectGateway(endpoint: Endpoint): Promise<GatewayClient> {
  if (previewParam('live', '0') === '1') {
    return liveConnect(endpoint);
  }
  await delay(STEP_MS);
  const net = endpoint.fingerprint256 === MAC.fingerprint && previewParam('mac', '') === 'off' ? 'flap' : previewParam('net', 'ok');
  if (net === 'network') {
    throw new GatewayError('transport', 'no route to host');
  }
  if (net === 'fingerprint') {
    throw new GatewayError('certificate', 'gateway certificate does not match the pinned fingerprint');
  }
  if (net === 'flap' && flapListed) {
    throw new GatewayError('transport', 'no route to host');
  }
  return simulated(endpoint.fingerprint256, net, previewParam('list', 'fixture'));
}
