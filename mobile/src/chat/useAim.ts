import { useEffect, useState } from 'react';
import { aimAt, type Aim } from './aim';
import type { OpenQuestion } from './lead';

export function useAim(questions: OpenQuestion[], asked: string | null, drafting: boolean, kept: Aim) {
  const [pinned, setPinned] = useState<Aim | null>(drafting ? kept : null);
  const [passed, setPassed] = useState<string[]>([]);
  const next = questions.find((question) => question.message === asked) ?? questions[0];
  const aim = pinned ?? aimAt(next !== undefined && passed.includes(next.message) ? undefined : next);

  useEffect(() => setPinned(drafting ? aim : null), [drafting]);

  function toLead() {
    if (aim !== 'lead') {
      setPassed((all) => [...all, aim.question]);
    }
    setPinned(drafting ? 'lead' : null);
  }

  function toQuestion() {
    if (next !== undefined) {
      setPassed((all) => all.filter((message) => message !== next.message));
      setPinned(drafting ? aimAt(next) : null);
    }
  }

  return { aim, next, pin: setPinned, toLead, toQuestion };
}
