import { useEffect, useState } from 'react';
import type { ThreadItem } from '../gateway/protocol';
import { drop, keep, recall } from '../platform/kept';

const KEPT_ITEMS = 40;
const MOST_CHARS = 200_000;
const SETTLE_MS = 1_500;

const leadKey = (project: string) => `known.lead.${project}`;
const draftKey = (project: string) => `known.draft.${project}`;

export type KeptChat = { items: ThreadItem[] | null; draft: string };

export function useKeptChat(project: string): KeptChat | null {
  const [kept, setKept] = useState<KeptChat | null>(null);
  useEffect(() => {
    let live = true;
    void Promise.all([
      recall(leadKey(project), (value) => (Array.isArray(value) ? (value as ThreadItem[]) : null)),
      recall(draftKey(project), (value) => (typeof value === 'string' ? value : null)),
    ]).then(([items, draft]) => {
      if (live) {
        setKept({ items, draft: draft ?? '' });
      }
    });
    return () => {
      live = false;
    };
  }, [project]);
  return kept;
}

function useSettled(run: () => void, on: unknown): void {
  useEffect(() => {
    const timer = setTimeout(run, SETTLE_MS);
    return () => clearTimeout(timer);
  }, [on]);
}

export function useKeepLead(project: string, items: ThreadItem[] | null, current: boolean): void {
  useSettled(() => {
    const last = items?.slice(-KEPT_ITEMS) ?? [];
    if (current && last.length > 0 && JSON.stringify(last).length <= MOST_CHARS) {
      keep(leadKey(project), last);
    }
  }, items);
}

export function keepDraft(project: string, draft: string): void {
  if (draft === '') {
    drop(draftKey(project));
    return;
  }
  keep(draftKey(project), draft);
}
