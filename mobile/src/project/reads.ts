import { callMethod } from '../gateway/methods';
import type { ChatOverview, RunRow, TaskRow } from '../gateway/protocol';
import { useLink } from '../link/context';
import type { WaitingEntry } from '../waiting/items';
import type { Loaded } from './loader';
import { useLoaded } from './useLoaded';

export function useTasks(project: string, live = true): Loaded<TaskRow[]> {
  return useLoaded(`tasks/${project}`, async (client) => (await callMethod(client, 'tasks.list', { project })).tasks, { live });
}

export function useRuns(project: string): Loaded<RunRow[]> {
  return useLoaded(`runs/${project}`, async (client) => (await callMethod(client, 'runs.list', { project })).runs, { live: true });
}

export function useOverview(project: string): Loaded<ChatOverview> {
  return useLoaded(`chat/${project}`, (client) => callMethod(client, 'chat.overview', { project }), { live: true });
}

export function useWaiting(): Loaded<WaitingEntry[]> {
  return useLink().waiting;
}
