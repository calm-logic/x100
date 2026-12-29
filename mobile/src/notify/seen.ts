import { keep, recall } from '../platform/kept';
import { readSeen, type Seen } from './news';

const seenKey = (computer: string) => `known.seen/${computer}`;

export function recallSeen(computer: string): Promise<Seen | null> {
  return recall(seenKey(computer), readSeen);
}

export function keepSeen(computer: string, seen: Seen): void {
  keep(seenKey(computer), seen);
}
