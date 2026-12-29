import { isRecord } from '../format/values';
import type { Project } from '../gateway/protocol';
import type { DeviceRecord } from '../pairing/store';
import { dropAll, keep, recall } from '../platform/kept';
import { computersOf, readLinked, type Linked } from './computers';
import type { KnownProjects } from './session';

export type Known = { linked: Linked[]; projects: Record<string, KnownProjects> };

export const NOTHING_KNOWN: Known = { linked: [], projects: {} };

const LINKED = 'known.computers';
const projectsKey = (id: string) => `known.projects/${id}`;

function readProjects(value: unknown): KnownProjects | null {
  if (!isRecord(value) || !Array.isArray(value.projects) || typeof value.listedAt !== 'number') {
    return null;
  }
  return { projects: value.projects as Project[], listedAt: value.listedAt };
}

export async function recallLinked(): Promise<Linked[]> {
  return (await recall(LINKED, readLinked)) ?? [];
}

export function keepLinked(linked: Linked[]): void {
  keep(LINKED, linked);
}

export async function recallKnown(record: DeviceRecord): Promise<Known> {
  const linked = await recallLinked();
  const held = await Promise.all(computersOf(record, linked).map(async ({ id }) => [id, await recall(projectsKey(id), readProjects)] as const));
  return { linked, projects: Object.fromEntries(held.flatMap(([id, known]) => (known === null ? [] : [[id, known]]))) };
}

export function keepProjects(id: string, known: KnownProjects): void {
  keep(projectsKey(id), known);
}

export function forgetKnown(): Promise<void> {
  return dropAll('known.');
}
