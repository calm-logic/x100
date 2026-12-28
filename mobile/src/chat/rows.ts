import type { ThreadItem } from '../gateway/protocol';

export type Speaker = 'you' | 'lead' | 'x100';
export type Choice = { label: string; description: string; recommended: boolean };
export type Question = { header: string; options: Choice[] };

type Placed = { id: string; position: number; at: number };
export type MessageRow = Placed & {
  kind: 'message';
  from: Speaker;
  text: string;
  message: string;
  inReplyTo: string | null;
  question: Question | null;
};
export type ReportRow = Placed & { kind: 'report'; completed: boolean; summary: string };
export type NeedRow = Placed & { kind: 'need' };
export type ChatRow = MessageRow | ReportRow | NeedRow;

const SPEAKERS = new Map<unknown, Speaker>([
  ['builder_to_lead', 'you'],
  ['lead_to_builder', 'lead'],
  ['daemon_to_builder', 'x100'],
]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function textOf(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function readQuestion(value: unknown): Question | null {
  if (!isRecord(value) || !Array.isArray(value.options)) {
    return null;
  }
  const options = value.options.filter(isRecord).map((option) => ({
    label: textOf(option.label),
    description: textOf(option.description),
    recommended: option.recommended === true,
  }));
  return { header: textOf(value.header), options };
}

export function readRow(item: ThreadItem): ChatRow | null {
  const { body } = item;
  const placed = { id: item.item_id, position: item.position, at: item.at };
  if (body.type === 'lead_message') {
    const from = SPEAKERS.get(body.route);
    if (from === undefined) {
      return null;
    }
    return {
      ...placed,
      kind: 'message',
      from,
      text: textOf(body.text),
      message: textOf(body.message),
      inReplyTo: typeof body.in_reply_to === 'string' ? body.in_reply_to : null,
      question: readQuestion(body.question),
    };
  }
  if (body.type === 'lead_report') {
    return { ...placed, kind: 'report', completed: body.outcome === 'completed', summary: textOf(body.summary) };
  }
  if (body.type === 'need' && isRecord(body.need) && !isRecord(body.need.settled)) {
    return { ...placed, kind: 'need' };
  }
  return null;
}

export type OpenQuestion = MessageRow & { question: Question };

export function openQuestions(rows: ChatRow[]): OpenQuestion[] {
  const messages = rows.filter((row) => row.kind === 'message');
  const answered = new Set(messages.map((row) => row.inReplyTo));
  return messages.filter(
    (row): row is OpenQuestion => row.from === 'lead' && row.question !== null && !answered.has(row.message),
  );
}
