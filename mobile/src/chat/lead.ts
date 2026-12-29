import type { ChatOverview, ChatTarget, ThreadItem } from '../gateway/protocol';
import { recordOf, textOf } from '../format/values';
import { blocksOfThread, type Block, type MessageBlock, type Question } from '../thread/blocks';

export type OpenQuestion = MessageBlock & { message: string; question: Question };

function lastAt<T>(changes: [number, T][], at: number, before: T): T {
  let held = before;
  for (const [from, value] of changes) {
    if (from > at) {
      return held;
    }
    held = value;
  }
  return held;
}

export function sameTarget(a: ChatTarget, b: ChatTarget): boolean {
  return typeof a === 'string' || typeof b === 'string' ? a === b : a.thread === b.thread;
}

function rootOf(target: ChatTarget): string | null {
  return typeof target === 'string' ? null : target.thread;
}

type Belongs = (item: ThreadItem) => boolean;

function afterOf(item: ThreadItem): number {
  return item.after ?? item.position;
}

function inConversation(overview: ChatOverview | null, target: ChatTarget, tasks: Map<string, string | null>): Belongs {
  if (overview === null || overview.conversations.length < 2) {
    return () => true;
  }
  const messages = new Map(overview.messages);
  const root = rootOf(target);
  return ({ body, ...item }) => {
    if (body.type === 'lead_message') {
      return (messages.get(textOf(body.message)) ?? null) === root;
    }
    if (body.type === 'lead_report') {
      return (tasks.get(textOf(body.task)) ?? null) === root;
    }
    return lastAt(overview.turns, afterOf({ body, ...item }), null) === root;
  };
}

export function conversationOf(overview: ChatOverview, message: string): ChatTarget {
  const root = new Map(overview.messages).get(message) ?? null;
  return root === null ? 'primary' : { thread: root };
}

function writtenIn({ body }: ThreadItem): string[] {
  const { items } = recordOf(body.written);
  return Array.isArray(items) ? items.map(textOf) : [];
}

export type LeadChat = {
  said: ThreadItem[];
  worked: ThreadItem[];
  since: number;
  overview: ChatOverview | null;
  target: ChatTarget;
  taskConversations: Map<string, string | null>;
};

function merged(posts: ThreadItem[], work: ThreadItem[]): ThreadItem[] {
  const places = new Map(work.map((item, index) => [item.item_id, index]));
  const out: ThreadItem[] = [];
  let from = 0;
  for (const post of posts) {
    const written = Math.max(...writtenIn(post).map((id) => places.get(id) ?? -1), -1);
    const later = work.findIndex((item, index) => index >= from && afterOf(item) >= afterOf(post));
    const until = written >= 0 ? written + 1 : later < 0 ? work.length : later;
    out.push(...work.slice(from, until), post);
    from = Math.max(from, until);
  }
  return [...out, ...work.slice(from)];
}

export function leadBlocks({ said, worked, since, overview, target, taskConversations }: LeadChat): Block[] {
  const hidden = new Set(overview?.held_back ?? []);
  const belongs = inConversation(overview, target, taskConversations);
  const isShown = (post: ThreadItem) => post.body.type !== 'need' && !(post.body.type === 'lead_report' && hidden.has(Number(post.body.seq)));
  const mine = said.filter((post) => isShown(post) && belongs(post));
  const asking = new Set(openQuestions(blocksOfThread(mine)).map((question) => question.message));
  const posts = mine.filter((post) => afterOf(post) >= since || asking.has(textOf(post.body.message)));
  const written = new Set(said.flatMap(writtenIn));
  const isDrawn = ({ item_id, body }: ThreadItem, after: number) => body.type !== 'text' || (!written.has(item_id) && lastAt(overview?.narration ?? [], after, true));
  const items = merged(posts, worked.filter(belongs));
  return blocksOfThread(items.filter((item) => isDrawn(item, afterOf(item))));
}

export function openQuestions(blocks: Block[]): OpenQuestion[] {
  const messages = blocks.filter((block) => block.kind === 'message');
  const answered = new Set(messages.map((message) => message.inReplyTo));
  return messages.filter(
    (message): message is OpenQuestion =>
      message.from === 'agent' && message.question !== null && message.message !== null && !answered.has(message.message),
  );
}
