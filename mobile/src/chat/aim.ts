import { FREE_FORM } from '../thread/blocks';
import type { OpenQuestion } from './lead';

export type AtQuestion = { question: string; header: string; options: boolean };
export type Aim = AtQuestion | 'lead';

export function aimAt(question: OpenQuestion | undefined): Aim {
  if (question === undefined) {
    return 'lead';
  }
  return { question: question.message, header: question.question.header, options: question.question.options.length > 0 };
}

export function readAim(value: unknown): Aim {
  if (typeof value !== 'object' || value === null) {
    return 'lead';
  }
  const { question, header, options } = value as Record<string, unknown>;
  return typeof question === 'string' && typeof header === 'string' && typeof options === 'boolean' ? { question, header, options } : 'lead';
}

export type Addressed = { body: string; inReplyTo: string | null };

export function addressed(text: string, aim: Aim, answered: Set<string>): Addressed {
  if (aim === 'lead' || answered.has(aim.question)) {
    return { body: text, inReplyTo: null };
  }
  return { body: aim.options && text !== '' ? `${FREE_FORM}${text}` : text, inReplyTo: aim.question };
}
