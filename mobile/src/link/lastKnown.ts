import { isRecord } from '../format/values';
import type { Project } from '../gateway/protocol';
import { dropAll, keep, recall } from '../platform/kept';
import type { KnownProjects } from './session';

const KEY = 'known.projects';

function read(value: unknown): KnownProjects | null {
  if (!isRecord(value) || !Array.isArray(value.projects) || typeof value.listedAt !== 'number') {
    return null;
  }
  return { projects: value.projects as Project[], listedAt: value.listedAt };
}

export function recallProjects(): Promise<KnownProjects | null> {
  return recall(KEY, read);
}

export function keepProjects(known: KnownProjects): void {
  keep(KEY, known);
}

export function forgetKnown(): Promise<void> {
  return dropAll('known.');
}
