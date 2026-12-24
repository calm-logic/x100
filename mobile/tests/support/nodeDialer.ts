import { connect, type TLSSocket } from 'node:tls';
import type { ByteStream, Dialer } from '../../src/gateway/transport';

function wrap(socket: TLSSocket): ByteStream {
  return {
    write: (bytes) => {
      socket.write(bytes);
    },
    close: () => {
      socket.destroy();
    },
    peerCertificateSha256: async () => socket.getPeerCertificate().fingerprint256 ?? null,
  };
}

export const nodeTlsDialer: Dialer = (host, port, events) =>
  new Promise((resolve, reject) => {
    let secure = false;
    const socket = connect({ host, port, rejectUnauthorized: false });
    socket.on('secureConnect', () => {
      secure = true;
      resolve(wrap(socket));
    });
    socket.on('data', (data: Buffer) => events.onData(new Uint8Array(data)));
    socket.on('error', (error) => {
      if (!secure) {
        reject(error);
      }
      events.onClose(error.message);
    });
    socket.on('close', () => events.onClose('socket closed'));
  });
