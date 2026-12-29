import { useEffect, useState } from 'react';
import { recordOf } from '../format/values';
import type { ThreadItem } from '../gateway/protocol';
import { readAim, type Aim } from './aim';
import { drop, keep, recall } from '../platform/kept';

const KEPT_ITEMS = 40;
const MOST_CHARS = 200_000;
const SETTLE_MS = 1_500;

const leadKey = (project: string) => `known.lead.${project}`;
const draftKey = (project: string) => `known.draft.${project}`;

export type KeptDraft = { text: string; aim: Aim };
export type KeptChat = { items: ThreadItem[] | null; draft: KeptDraft };

const NO_DRAFT: KeptDraft = { text: '', aim: 'lead' };

export function readDraft(value: unknown): KeptDraft | null {
  if (typeof value === 'string') {
    return { text: value, aim: 'lead' };
  }
  const { text, aim } = recordOf(value);
  return typeof text === 'string' ? { text, aim: readAim(aim) } : null;
}

export function useKeptChat(project: string): KeptChat | null {
  const [kept, setKept] = useState<KeptChat | null>(null);
  useEffect(() => {
    let live = true;
    void Promise.all([
      recall(leadKey(project), (value) => (Array.isArray(value) ? (value as ThreadItem[]) : null)),
      recall(draftKey(project), readDraft),
    ]).then(([items, draft]) => {
      if (live) {
        setKept({ items, draft: draft ?? NO_DRAFT });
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

export function keepDraft(project: string, draft: KeptDraft): void {
  if (draft.text === '') {
    drop(draftKey(project));
    return;
  }
  keep(draftKey(project), draft);
}
