import type { ChatTarget } from '../gateway/protocol';
import type { MessageBlock } from '../thread/blocks';
import { sameTarget } from './lead';

export type Pending = { id: string; text: string; at: number; target: ChatTarget; message: string | null };

export function pendingBlocks(pending: Pending[], target: ChatTarget, arrived: Set<string>): MessageBlock[] {
  return pending
    .filter((sent) => sameTarget(sent.target, target) && (sent.message === null || !arrived.has(sent.message)))
    .map(({ id, text, at }) => ({
      kind: 'message',
      id,
      after: Number.MAX_SAFE_INTEGER,
      at,
      from: 'you',
      author: null,
      text,
      message: null,
      inReplyTo: null,
      question: null,
      running: true,
    }));
}
