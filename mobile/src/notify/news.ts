import { isRecord } from '../format/values';
import type { Project } from '../gateway/protocol';
import { plain } from '../markdown/plain';
import type { WaitingEntry } from '../waiting/items';

export type Opens = { waiting: string } | { project: string };
export type Notice = { id: string; title: string; body: string; opens: Opens };
export type Seen = { waiting: string[]; replies: Record<string, number> };

export function readSeen(value: unknown): Seen | null {
  if (!isRecord(value) || !Array.isArray(value.waiting) || !isRecord(value.replies)) {
    return null;
  }
  return { waiting: value.waiting.map(String), replies: value.replies as Record<string, number> };
}

export function seenNow(waiting: WaitingEntry[], projects: Project[]): Seen {
  return {
    waiting: waiting.map((entry) => entry.id),
    replies: Object.fromEntries(projects.map((project) => [project.project, project.last?.at ?? 0])),
  };
}

export function newsSince(seen: Seen, waiting: WaitingEntry[], projects: Project[]): Notice[] {
  const waits = waiting
    .filter((entry) => !seen.waiting.includes(entry.id))
    .map((entry) => ({ id: entry.id, title: `${entry.projectName}: ${entry.label}`, body: plain(entry.title), opens: { waiting: entry.id } }));
  const asking = new Set(waits.map((notice) => notice.id.split('/')[0]));
  const replies = projects.flatMap(({ project, name, archived, last }) => {
    const before = seen.replies[project];
    if (last === undefined || last.by_builder || archived || asking.has(project) || (before !== undefined && last.at <= before)) {
      return [];
    }
    return [{ id: `reply/${project}`, title: name, body: plain(last.text), opens: { project } }];
  });
  return [...waits, ...replies];
}

export function readOpens(value: unknown): Opens | null {
  if (!isRecord(value)) {
    return null;
  }
  if (typeof value.waiting === 'string') {
    return { waiting: value.waiting };
  }
  return typeof value.project === 'string' ? { project: value.project } : null;
}
