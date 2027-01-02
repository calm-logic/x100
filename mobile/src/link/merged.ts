import type { Project } from '../gateway/protocol';
import type { WaitingEntry } from '../waiting/items';
import type { Link } from './context';
import type { LinkSnapshot } from './session';

export type Place = { computer: string | null; away: boolean };
export type PlacedProject = Project & Place;
export type PlacedEntry = WaitingEntry & Place;

type Shown = Pick<Link, 'snapshot'> & { computer: { name: string } };

function isAway({ phase, attempt }: LinkSnapshot): boolean {
  return phase === 'retrying' || phase === 'failed' || (phase === 'connecting' && attempt > 1);
}

function placeOf({ computer, snapshot }: Shown, several: boolean): Place {
  return { computer: several ? computer.name : null, away: several && isAway(snapshot) };
}

function merged<L extends Shown, T extends object>(links: L[], itemsOf: (link: L) => T[] | null): (T & Place)[] | null {
  const known = links.filter((link) => itemsOf(link) !== null);
  if (known.length === 0) {
    return null;
  }
  return known.flatMap((link) => (itemsOf(link) ?? []).map((item) => ({ ...item, ...placeOf(link, links.length > 1) })));
}

export function everyProject(links: Shown[]): PlacedProject[] | null {
  return merged(links, (link) => link.snapshot.projects);
}

export function everyWaiting(links: (Shown & { waiting: { value: WaitingEntry[] | null } })[]): PlacedEntry[] | null {
  return merged(links, (link) => link.waiting.value)?.sort((a, b) => a.since - b.since) ?? null;
}
