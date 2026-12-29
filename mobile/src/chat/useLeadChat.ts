import { useEffect, useMemo, useRef, useState } from 'react';
import { callMethod } from '../gateway/methods';
import { LEAD_THREAD, type ChatPick, type ChatTarget, type ThreadItem } from '../gateway/protocol';
import { useLink } from '../link/LinkProvider';
import type { Photo } from '../photos/pick';
import { useOverview, useTasks } from '../project/reads';
import { runningWork, turnOf } from '../thread/blocks';
import { useThread } from '../thread/useThread';
import { leadBlocks, openQuestions } from './lead';
import { pendingBlocks, type Pending } from './outbox';
import { sendMessage } from './send';

export function useLeadChat(project: string, target: ChatTarget, seed: ThreadItem[] | null, onTarget: (target: ChatTarget) => void) {
  const { client, watchClosely, during } = useLink();
  const overview = useOverview(project);
  const tasks = useTasks(project, false);
  const lead = overview.value?.lead ?? null;
  const run = overview.value?.run ?? null;
  const said = useThread(project, LEAD_THREAD, client, seed);
  const worked = useThread(project, lead === null || run === null ? null : { agent: lead, run }, client);

  const [pending, setPending] = useState<Pending[]>([]);
  const [opened, setOpened] = useState<[string, string][]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const count = useRef(0);

  const saidRows = said.items?.length ?? 0;
  const turn = worked.items === null ? null : turnOf(worked.items);
  const { refresh } = overview;
  const { refresh: refreshTasks } = tasks;
  useEffect(() => {
    if (saidRows > 0) {
      void refresh();
      void refreshTasks();
    }
  }, [saidRows, turn?.working, refresh, refreshTasks]);

  const held = overview.value;
  const placed = useMemo(() => (held === null ? null : { ...held, messages: [...opened, ...held.messages] }), [held, opened]);
  const taskConversations = useMemo(() => new Map((tasks.value ?? []).map((task) => [task.task, task.conversation])), [tasks.value]);
  const blocks = useMemo(() => {
    const items = said.items ?? [];
    const arrived = new Set(items.map((item) => item.body.message).filter((id) => typeof id === 'string'));
    const first = worked.earlier ? worked.items?.[0] : undefined;
    const since = first === undefined ? 0 : (first.after ?? 0);
    const drawn = target === 'new' ? [] : leadBlocks({ said: items, worked: worked.items ?? [], since, overview: placed, target, taskConversations });
    return [...drawn, ...pendingBlocks(pending, target, arrived)];
  }, [said.items, worked.items, worked.earlier, placed, target, taskConversations, pending]);

  const answered = useMemo(() => new Set((said.items ?? []).map((item) => item.body.in_reply_to).filter((id) => typeof id === 'string')), [said.items]);

  const working = (turn?.working ?? held?.phase === 'working') && target !== 'new';
  useEffect(() => {
    if (!working) {
      setStopping(false);
    }
  }, [working]);

  const last = blocks.at(-1);
  const awaiting = !working && last?.kind === 'message' && last.from === 'you';
  useEffect(() => {
    if (!awaiting) {
      return;
    }
    watchClosely(true);
    return () => watchClosely(false);
  }, [awaiting, watchClosely]);

  const workRead = overview.problem !== null || (held !== null && (run === null || worked.items !== null || worked.problem !== null));
  const ready = said.items !== null && (client === null || workRead);

  async function send(body: string, photos: Photo[], inReplyTo: string | null, pick: ChatPick | null): Promise<boolean> {
    if (client === null) {
      return false;
    }
    const id = `pending:${++count.current}`;
    setProblem(null);
    setPending((all) => [...all, { id, text: body, pictures: photos.map(({ id: picture, uri }) => ({ id: picture, uri })), at: Date.now(), target, message: null, inReplyTo }]);
    const { message, problem: unsent } = await during(sendMessage(client, project, { body, photos, inReplyTo, target, pick }));
    if (unsent !== null) {
      setPending((all) => all.filter((sent) => sent.id !== id));
      setProblem(unsent);
      return false;
    }
    const into = target === 'new' ? { thread: message } : target;
    if (typeof into !== 'string') {
      setOpened((all) => [...all, [message, into.thread]]);
    }
    setPending((all) => all.map((sent) => (sent.id === id ? { ...sent, target: into, message } : sent)));
    if (target === 'new') {
      onTarget(into);
    }
    return true;
  }

  async function stop(): Promise<void> {
    if (client === null || lead === null) {
      return;
    }
    setStopping(true);
    try {
      await callMethod(client, 'agents.interrupt_turn', { project, agent: lead });
    } catch {
      setStopping(false);
    }
  }

  return {
    blocks,
    questions: openQuestions(blocks),
    answered,
    ready,
    failed: said.items === null && said.problem !== null,
    reload: said.reload,
    earlier: worked.earlier,
    loadEarlier: worked.loadEarlier,
    overview: held,
    tasks: tasks.value,
    said,
    working,
    since: turn?.since ?? null,
    doing: runningWork(blocks),
    stopping,
    stop,
    send,
    problem,
  };
}
