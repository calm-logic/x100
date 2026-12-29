import type { RunRow, TaskRow, TaskStatus } from '../gateway/protocol';
import { taskLabel } from '../format/values';
import type { Tone } from '../ui/Text';

export type Filter = 'all' | TaskStatus;

const LABELS: Record<TaskStatus, string> = {
  in_progress: 'In progress',
  in_review: 'In review',
  open: 'Open',
  pending: 'Pending',
  done: 'Done',
  cancelled: 'Cancelled',
};
const ORDER = Object.keys(LABELS) as TaskStatus[];

export function statusDot({ status, needs_you }: TaskRow): { tone: Tone; hollow: boolean } {
  if (needs_you > 0) {
    return { tone: 'ask', hollow: false };
  }
  switch (status) {
    case 'in_progress':
      return { tone: 'live', hollow: false };
    case 'in_review':
      return { tone: 'text', hollow: false };
    case 'done':
      return { tone: 'dim', hollow: false };
    default:
      return { tone: 'dim', hollow: true };
  }
}

export function filtersOf(tasks: TaskRow[]): { key: Filter; label: string; count: number }[] {
  const counted = ORDER.map((key) => ({ key, label: LABELS[key], count: tasks.filter((task) => task.status === key).length }));
  return [{ key: 'all', label: 'All', count: tasks.length }, ...counted.filter(({ count }) => count > 0)];
}

export type Placed = { task: TaskRow; depth: number };

export function placedTasks(tasks: TaskRow[], filter: Filter, query: string): Placed[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = tasks.filter((task) => {
    const text = `${taskLabel(task.number)} ${task.title} ${task.assignee_name ?? ''}`.toLowerCase();
    return (filter === 'all' || task.status === filter) && words.every((word) => text.includes(word));
  });
  if (filter !== 'all' || words.length > 0) {
    return shown.map((task) => ({ task, depth: 0 }));
  }
  const parents = new Map(tasks.map((task) => [task.task, task.parent]));
  const depthOf = (task: TaskRow) => {
    let depth = 0;
    for (let at = task.parent; at !== null && depth < 3; at = parents.get(at) ?? null) {
      depth++;
    }
    return depth;
  };
  return shown.map((task) => ({ task, depth: depthOf(task) }));
}

const WORKING = new Set(['opened', 'working']);

export function isWorking({ phase }: RunRow): boolean {
  return WORKING.has(phase);
}

export function isOver({ phase }: RunRow): boolean {
  return phase === 'ended' || phase === 'failed';
}

export function phaseLabel({ phase }: RunRow): string {
  switch (phase) {
    case 'opened':
      return 'Starting';
    case 'working':
      return 'Working';
    case 'waiting':
    case 'warm':
      return 'Waiting';
    case 'ended':
      return 'Finished';
    case 'failed':
      return 'Failed';
  }
}

export function sortedRuns(runs: RunRow[]): RunRow[] {
  return [...runs].sort((a, b) => Number(isWorking(b)) - Number(isWorking(a)) || Number(isOver(a)) - Number(isOver(b)) || b.active - a.active);
}

export function latestRunOf(runs: RunRow[], task: string): RunRow | null {
  return runs.filter((row) => row.run.task === task && row.run.purpose === 'work').sort((a, b) => b.opened - a.opened)[0] ?? null;
}
