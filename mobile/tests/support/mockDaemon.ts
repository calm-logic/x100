import { mkdtempSync, rmSync } from 'node:fs';
import { createServer, type Socket } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { Project } from '../../src/gateway/protocol';

export type DaemonRequest = { method: string; params: Record<string, unknown> };

export type MockDaemon = {
  socketPath: string;
  requests: DaemonRequest[];
  build: string;
  protocol: number;
  dropNextList: boolean;
  drop(): void;
  close(): Promise<void>;
};

export const MOCK_PROJECTS: Project[] = [
  { agents: 2, archived: false, dir: '/mock/orchard', live: true, name: 'Orchard', project: 'prj_00000000000000000000000009' },
];

export async function startMockDaemon(): Promise<MockDaemon> {
  const folder = mkdtempSync(join(tmpdir(), 'x100d-'));
  const sockets = new Set<Socket>();

  function answer(socket: Socket, line: string): void {
    const { id, method, params } = JSON.parse(line) as DaemonRequest & { id: number };
    daemon.requests.push({ method, params });
    const send = (body: object) => socket.write(`${JSON.stringify({ jsonrpc: '2.0', id, ...body })}\n`);
    const welcome = { build: daemon.build, pid: 4242, protocol: daemon.protocol, replacing: false };
    if (method === 'hello') {
      if (params.build !== daemon.build || params.protocol !== daemon.protocol) {
        send({ error: { code: -32005, message: 'must be the same build', data: welcome } });
        socket.end();
        return;
      }
      send({ result: welcome });
      return;
    }
    if (method !== 'projects.list') {
      send({ error: { code: -32601, message: 'method not found' } });
      return;
    }
    if (daemon.dropNextList) {
      daemon.dropNextList = false;
      socket.destroy();
      return;
    }
    send({ result: { projects: MOCK_PROJECTS } });
  }

  const server = createServer((socket) => {
    let buffer = '';
    sockets.add(socket);
    socket.on('close', () => sockets.delete(socket));
    socket.setEncoding('utf8');
    socket.on('data', (chunk: string) => {
      const lines = (buffer + chunk).split('\n');
      buffer = lines.pop() ?? '';
      lines.forEach((line) => answer(socket, line));
    });
  });

  const daemon: MockDaemon = {
    socketPath: join(folder, 'd.sock'),
    requests: [],
    build: 'abc123def456',
    protocol: 3,
    dropNextList: false,
    drop() {
      sockets.forEach((socket) => socket.destroy());
    },
    async close() {
      daemon.drop();
      await new Promise<void>((resolve) => server.close(() => resolve()));
      rmSync(folder, { recursive: true, force: true });
    },
  };
  await new Promise<void>((resolve) => server.listen(daemon.socketPath, resolve));
  return daemon;
}
