import type { ChatTarget } from '../gateway/protocol';
import { answerText, type MessageBlock, type Picture } from '../thread/blocks';
import { sameTarget } from './lead';

export type Pending = { id: string; text: string; pictures: Picture[]; at: number; target: ChatTarget; message: string | null; inReplyTo: string | null };

export function pendingBlocks(pending: Pending[], target: ChatTarget, arrived: Set<string>): MessageBlock[] {
  return pending
    .filter((sent) => sameTarget(sent.target, target) && (sent.message === null || !arrived.has(sent.message)))
    .map(({ id, text, pictures, at, inReplyTo }) => ({
      kind: 'message',
      id,
      after: Number.MAX_SAFE_INTEGER,
      at,
      from: 'you',
      author: null,
      text: answerText(text, inReplyTo),
      message: null,
      inReplyTo,
      question: null,
      pictures,
      running: true,
    }));
}
