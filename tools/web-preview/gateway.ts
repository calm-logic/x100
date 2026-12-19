import type { Endpoint, GatewayClient } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import { REFUSED_CODE } from '../../src/gateway/protocol';
import { previewParam } from './query';

const STEP_MS = 700;

function failure(net: string): GatewayError | null {
  if (net === 'refused') {
    return new GatewayError('rpc', 'refused', REFUSED_CODE);
  }
  if (net === 'network') {
    return new GatewayError('transport', 'no route to host');
  }
  if (net === 'fingerprint') {
    return new GatewayError('certificate', 'gateway certificate does not match the pinned fingerprint');
  }
  return null;
}

type Waiter = { resolve: (value: unknown) => void; reject: (error: GatewayError) => void };

function liveConnect(endpoint: Endpoint): Promise<GatewayClient> {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(`wss://${endpoint.host}:${endpoint.port}`);
    const pending = new Map<number, Waiter>();
    let nextId = 1;
    socket.onerror = () => reject(new GatewayError('transport', 'connection failed'));
    socket.onmessage = (event: MessageEvent<string>) => {
      const message = JSON.parse(event.data) as { id: number; result?: unknown; error?: { code: number; message: string } };
      const waiter = pending.get(message.id);
      pending.delete(message.id);
      if (message.error !== undefined) {
        waiter?.reject(new GatewayError('rpc', message.error.message, message.error.code));
      } else {
        waiter?.resolve(message.result);
      }
    };
    socket.onopen = () => {
      const client = {
        call: (method: string, params: unknown) =>
          new Promise((done, fail) => {
            const id = nextId++;
            pending.set(id, { resolve: done, reject: fail });
            socket.send(JSON.stringify({ jsonrpc: '2.0', id, method, params }));
          }),
        close: () => socket.close(),
      };
      resolve(client as unknown as GatewayClient);
    };
  });
}

export async function connectGateway(endpoint: Endpoint): Promise<GatewayClient> {
  if (previewParam('live', '0') === '1') {
    return liveConnect(endpoint);
  }
  await new Promise((done) => setTimeout(done, STEP_MS));
  const error = failure(previewParam('net', 'ok'));
  if (error !== null && error.kind !== 'rpc') {
    throw error;
  }
  const client = {
    call: async () => {
      await new Promise((done) => setTimeout(done, STEP_MS));
      if (error !== null) {
        throw error;
      }
      return {};
    },
    close: () => undefined,
  };
  return client as unknown as GatewayClient;
}
