import type { MethodName, OfTask, Params, WaitingItem } from '../gateway/protocol';

type RequestOf<M extends MethodName> = { method: M; params: Params<M> };
export type SettleRequest = RequestOf<'actions.decide'> | RequestOf<'merges.check_again'> | RequestOf<'projects.resume'>;

export type Way =
  | { way: 'ask'; label: string; request: SettleRequest }
  | { way: 'send_back'; merge: OfTask }
  | { way: 'chat'; message: string | null };

export type WaitingEntry = {
  id: string;
  kind: string;
  project: string;
  task: string | null;
  projectName: string;
  since: number;
  label: string;
  title: string;
  detail: string | null;
  why: string | null;
  ways: Way[];
  note: string | null;
};

const ON_THE_DESKTOP = 'Settle this on the desktop.';
const SHARES_A_PATH = 'This shares a folder with the agents. Approve it on the desktop.';
const NOT_SHOWN_WHOLE = 'This is too long to show here. Approve it on the desktop.';

type Settling = { ways: Way[]; note: string | null };

function text(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function kindOf({ waiting }: WaitingItem): { kind: string; fields: Record<string, unknown> } {
  if (typeof waiting.kind === 'string') {
    return { kind: waiting.kind, fields: {} };
  }
  const [kind = '', fields = {}] = Object.entries(waiting.kind)[0] ?? [];
  return { kind, fields };
}

function isUnanswered(kind: string, { why }: Record<string, unknown>): boolean {
  return kind === 'stuck' && typeof why === 'object' && why !== null && 'unanswered' in why;
}

function settling(item: WaitingItem, kind: string, fields: Record<string, unknown>): Settling {
  const { project } = item;
  const action = text(fields.action);
  const task = text(fields.task);
  const decide = (label: string, decision: 'approved' | 'denied'): Way => ({
    way: 'ask',
    label,
    request: { method: 'actions.decide', params: { project, action, decision } },
  });
  const approve = decide('Approve', 'approved');
  const deny = decide('Deny', 'denied');
  const sendBack: Way = { way: 'send_back', merge: { project, task } };

  if (kind === 'held' && item.asks_for_a_path) {
    return { ways: [deny], note: SHARES_A_PATH };
  }
  if (kind === 'held' && item.cut) {
    return { ways: [deny], note: NOT_SHOWN_WHOLE };
  }
  if (kind === 'held') {
    return { ways: [approve, deny], note: null };
  }
  if (kind === 'merge') {
    return { ways: [approve, sendBack], note: null };
  }
  if (kind === 'check') {
    const again: Way = { way: 'ask', label: 'Check again', request: { method: 'merges.check_again', params: { project, task } } };
    return { ways: [again, sendBack], note: null };
  }
  if (kind === 'paused') {
    return { ways: [{ way: 'ask', label: 'Resume', request: { method: 'projects.resume', params: { project } } }], note: null };
  }
  if (kind === 'question' || isUnanswered(kind, fields)) {
    return { ways: [{ way: 'chat', message: text(fields.message) || null }], note: null };
  }
  return { ways: [], note: ON_THE_DESKTOP };
}

export function readWaiting(item: WaitingItem): WaitingEntry {
  const { kind, fields } = kindOf(item);
  const of = text(fields.action) || text(fields.task) || text(fields.message) || text(fields.agent);
  return {
    id: `${item.project}/${kind}/${of || JSON.stringify(fields.target ?? null)}`,
    kind,
    project: item.project,
    task: text(fields.task) || null,
    projectName: item.name ?? 'Unnamed project',
    since: item.waiting.since,
    label: item.label,
    title: item.title,
    detail: item.detail,
    why: item.why,
    ...settling(item, kind, fields),
  };
}
