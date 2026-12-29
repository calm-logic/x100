import type { GatewayClient } from '../gateway/client';
import { toGatewayError, type GatewayError } from '../gateway/errors';
import { METHOD_NOT_FOUND_CODE } from '../gateway/protocol';

const held = new Map<string, unknown>();

export function forgetLoaded(): void {
  held.clear();
}

export function heldValue<T>(key: string): T | null {
  return (held.get(key) as T | undefined) ?? null;
}

export const OLD_DAEMON = 'Update x100 on the desktop to see this.';
export const NOT_LOADED = 'This did not load.';

function wording({ code, kind, message }: GatewayError): string {
  if (code === METHOD_NOT_FOUND_CODE) {
    return OLD_DAEMON;
  }
  return kind === 'rpc' ? message : NOT_LOADED;
}

export type LoadState<T> = { value: T | null; problem: string | null };
export type Loaded<T> = LoadState<T> & { refreshing: boolean; reload: () => void; refresh: () => Promise<void> };
export type Read<T> = (client: GatewayClient) => Promise<T>;

export class Loader<T> {
  private generation = 0;
  private shown = 0;

  constructor(
    private readonly key: string,
    private readonly show: (state: LoadState<T>) => void,
  ) {}

  async load(client: GatewayClient | null, read: Read<T>): Promise<void> {
    const generation = ++this.generation;
    if (client === null) {
      return;
    }
    try {
      const value = await read(client);
      if (this.isNews(generation)) {
        held.set(this.key, value);
        this.show({ value, problem: null });
      }
    } catch (error) {
      if (this.isNews(generation)) {
        this.show({ value: heldValue<T>(this.key), problem: wording(toGatewayError(error, 'protocol')) });
      }
    }
  }

  drop(): void {
    this.shown = this.generation;
  }

  private isNews(generation: number): boolean {
    if (generation <= this.shown) {
      return false;
    }
    this.shown = generation;
    return true;
  }
}
