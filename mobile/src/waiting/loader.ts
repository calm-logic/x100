import type { GatewayClient } from '../gateway/client';
import { toGatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import { METHOD_NOT_FOUND_CODE } from '../gateway/protocol';
import { readWaiting, type WaitingEntry } from './items';

export type WaitingState = { entries: WaitingEntry[] | null; problem: string | null };

const OLD_DAEMON = 'Update x100 on the desktop to see this list.';
const NOT_LOADED = 'The list did not load.';

export class WaitingLoader {
  private generation = 0;
  private entries: WaitingEntry[] | null = null;

  constructor(private readonly show: (state: WaitingState) => void) {}

  async load(client: GatewayClient | null): Promise<void> {
    const generation = ++this.generation;
    if (client === null) {
      return;
    }
    try {
      const { waiting } = await callMethod(client, 'waiting.list', {});
      if (generation !== this.generation) {
        return;
      }
      this.entries = waiting.map(readWaiting);
      this.show({ entries: this.entries, problem: null });
    } catch (error) {
      if (generation === this.generation) {
        const { code } = toGatewayError(error, 'protocol');
        this.show({ entries: this.entries, problem: code === METHOD_NOT_FOUND_CODE ? OLD_DAEMON : NOT_LOADED });
      }
    }
  }

  drop(): void {
    this.generation++;
  }
}
