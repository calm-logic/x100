import { base64 } from '@scure/base';
import TcpSocket from 'react-native-tcp-socket';
import type { ByteStream, Dialer, StreamEvents } from './transport';

type NativeTlsSocket = {
  setEncoding(encoding: 'base64'): unknown;
  on(event: 'data', listener: (data: string) => void): unknown;
  on(event: 'error', listener: (error: Error) => void): unknown;
  on(event: 'close', listener: () => void): unknown;
  write(data: string, encoding: 'base64'): unknown;
  destroy(): unknown;
  getPeerCertificate(): Promise<{ fingerprint256?: string } | null>;
};

function wrap(socket: NativeTlsSocket): ByteStream {
  return {
    write: (bytes) => {
      socket.write(base64.encode(bytes), 'base64');
    },
    close: () => {
      socket.destroy();
    },
    peerCertificateSha256: async () => {
      const certificate = await socket.getPeerCertificate();
      return certificate?.fingerprint256 ?? null;
    },
  };
}

function listen(socket: NativeTlsSocket, events: StreamEvents, reject: (error: Error) => void): void {
  socket.setEncoding('base64');
  socket.on('data', (data) => events.onData(base64.decode(data)));
  socket.on('error', (error) => {
    events.onClose(error.message);
    reject(error);
  });
  socket.on('close', () => events.onClose('socket closed'));
}

export const tcpTlsDialer: Dialer = (host, port, events) =>
  new Promise((resolve, reject) => {
    const options = { host, port, rejectUnauthorized: false };
    const socket: NativeTlsSocket = TcpSocket.connectTLS(options, () => resolve(wrap(socket)));
    listen(socket, events, reject);
  });
