export type ByteStream = {
  write(bytes: Uint8Array): void;
  close(): void;
  peerCertificateSha256(): Promise<string | null>;
};

export type StreamEvents = {
  onData(bytes: Uint8Array): void;
  onClose(reason: string): void;
};

export type Dialer = (host: string, port: number, events: StreamEvents) => Promise<ByteStream>;
