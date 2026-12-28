import { keep, recall } from '../platform/kept';
import { readSeen, type Seen } from './news';

const KEY = 'known.seen';

export function recallSeen(): Promise<Seen | null> {
  return recall(KEY, readSeen);
}

export function keepSeen(seen: Seen): void {
  keep(KEY, seen);
}
