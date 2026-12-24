export type GatewayErrorKind = 'rpc' | 'timeout' | 'closed' | 'protocol' | 'certificate' | 'transport' | 'keystore';

export class GatewayError extends Error {
  constructor(
    readonly kind: GatewayErrorKind,
    message: string,
    readonly code?: number,
    readonly data?: unknown,
  ) {
    super(message);
    this.name = 'GatewayError';
  }
}

export function toGatewayError(error: unknown, fallback: GatewayErrorKind): GatewayError {
  if (error instanceof GatewayError) {
    return error;
  }
  const detail = error instanceof Error ? error.message : String(error);
  return new GatewayError(fallback, detail);
}
