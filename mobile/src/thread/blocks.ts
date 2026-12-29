import { isRecord, oneLine, parsed, recordOf, textOf, textOrNull, type Fields } from '../format/values';
import type { ThreadItem, ThreadKey } from '../gateway/protocol';
import { callTitle, doing, editsOf, kindOf, shortName, spawns, type CallKind, type Edit } from './calls';

export type Speaker = 'you' | 'agent' | 'x100';
export type Option = { label: string; description: string; recommended: boolean };
export type Question = { header: string; options: Option[] };

type Placed = { id: string; after: number; at: number };

export type Thought = Placed & { type: 'thought'; text: string; running: boolean };
export type Call = Placed & {
  type: 'call';
  name: string;
  input: unknown;
  kind: CallKind;
  title: string;
  doing: string;
  edits: Edit[];
  output: string | null;
  failed: boolean;
  running: boolean;
  until: number | null;
};
export type Part = Thought | Call;

export type Picture = { id: string; uri: string | null };

export type MessageBlock = Placed & {
  kind: 'message';
  from: Speaker;
  author: string | null;
  text: string;
  message: string | null;
  inReplyTo: string | null;
  question: Question | null;
  pictures: Picture[];
  running: boolean;
};
export type WorkBlock = Placed & { kind: 'work'; parts: Part[] };
export type SubagentBlock = Placed & {
  kind: 'subagent';
  title: string;
  type: string | null;
  call: string;
  to: ThreadKey | null;
  state: 'running' | 'done' | 'failed';
  summary: string | null;
  until: number | null;
};
export type ActionStanding = 'waiting' | 'approved' | 'denied' | 'failed' | 'done';
export type ActionBlock = Placed & { kind: 'action'; action: string; text: string; standing: ActionStanding; error: string | null };
export type LineBlock = Placed & { kind: 'line'; text: string; tone: 'dim' | 'error' };
export type ReportBlock = Placed & { kind: 'report'; author: string | null; completed: boolean; text: string };
export type NeedBlock = Placed & { kind: 'need' };
export type GivenBlock = Placed & { kind: 'given'; text: string };
export type AskBlock = Placed & { kind: 'ask'; author: string | null; text: string };
export type Block =
  | MessageBlock
  | WorkBlock
  | SubagentBlock
  | ActionBlock
  | LineBlock
  | ReportBlock
  | NeedBlock
  | GivenBlock
  | AskBlock;

const SPEAKERS = new Map<unknown, Speaker>([
  ['builder_to_lead', 'you'],
  ['lead_to_builder', 'agent'],
  ['daemon_to_builder', 'x100'],
]);

const NOTED = new Set(['held', 'approved', 'denied']);
const NOTE_CHARS = 400;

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

function speakerOf(author: string | undefined): Speaker {
  if (author === 'builder') {
    return 'you';
  }
  return author === 'x100' || author === 'daemon' ? 'x100' : 'agent';
}

function picturesOf(attachments: unknown): Picture[] {
  return Array.isArray(attachments) ? attachments.map((file) => ({ id: textOf(file), uri: null })) : [];
}

export const FREE_FORM = 'free-form: ';

export function withoutMark(text: string): string {
  return text.startsWith(FREE_FORM) ? text.slice(FREE_FORM.length) : text;
}

export function answerText(text: string, inReplyTo: string | null): string {
  return inReplyTo === null ? text : withoutMark(text);
}

function messageOf(placed: Placed, from: Speaker, author: string | null, text: string): MessageBlock {
  return { ...placed, kind: 'message', from, author, text, message: null, inReplyTo: null, question: null, pictures: [], running: false };
}

function standingOf(step: Fields): ActionStanding {
  switch (step.type) {
    case 'held':
      return 'waiting';
    case 'approved':
      return 'approved';
    case 'denied':
      return 'denied';
    case 'failed':
      return 'failed';
    default:
      return 'done';
  }
}

function reviewed(body: Fields): string {
  if (body.verdict === 'accept') {
    return 'Accepted';
  }
  const verdict = recordOf(body.verdict);
  const note = textOrNull(recordOf(verdict.send_back).note);
  if (note !== null) {
    return `Sent back: ${note}`;
  }
  const reason = textOrNull(recordOf(verdict.discard).reason);
  return reason === null ? 'Reviewed' : `Discarded: ${reason}`;
}

const TASK_NOTES: Record<string, (text: string) => string> = {
  merged: (text) => `Merged as ${text.slice(0, 9)}`,
  cancelled: (text) => `Cancelled: ${text}`,
  merge_failed: (text) => `The merge failed: ${oneLine(text, NOTE_CHARS)}`,
  evidence_file: (text) => `Attached ${text.replace(/ \(fil_\w+\)$/, '')}`,
};

function noted(body: Fields): string {
  const text = textOf(body.text);
  return TASK_NOTES[textOf(body.kind)]?.(text) ?? text;
}

function turnLine(body: Fields): LineBlock['text'] | null {
  const how = recordOf(body.how);
  if (how.type === 'interrupted') {
    return 'Stopped';
  }
  return how.type === 'failed' ? `The turn failed: ${oneLine(textOf(how.detail), NOTE_CHARS)}` : null;
}

export type Reading = { given: boolean };

class Builder {
  readonly blocks: Block[] = [];
  private readonly calls = new Map<string, Call>();
  private readonly spawned = new Map<string, SubagentBlock>();
  private readonly actions = new Map<string, ActionBlock>();
  private readonly steps = new Map<string, Set<string>>();

  constructor(private readonly reading: Reading) {}

  private part(part: Part): void {
    const last = this.blocks.at(-1);
    if (last?.kind === 'work') {
      last.parts.push(part);
      return;
    }
    this.blocks.push({ kind: 'work', id: `work:${part.id}`, after: part.after, at: part.at, parts: [part] });
  }

  private line(placed: Placed, text: string | null, tone: LineBlock['tone'] = 'dim'): void {
    if (text !== null && text !== '') {
      this.blocks.push({ ...placed, kind: 'line', text, tone });
    }
  }

  private call(placed: Placed, key: string, name: string, input: unknown): Call {
    const known = this.calls.get(key);
    if (known !== undefined) {
      return known;
    }
    const call: Call = {
      ...placed,
      type: 'call',
      name,
      input,
      kind: kindOf(name),
      title: callTitle(name, input),
      doing: doing(name, input),
      edits: editsOf(name, input),
      output: null,
      failed: false,
      running: true,
      until: null,
    };
    this.calls.set(key, call);
    this.part(call);
    return call;
  }

  private subagent(placed: Placed, key: string, title: string, type: string | null): SubagentBlock {
    const known = this.spawned.get(key);
    if (known !== undefined) {
      return known;
    }
    const block: SubagentBlock = { ...placed, kind: 'subagent', title, type, call: key, to: null, state: 'running', summary: null, until: null };
    this.spawned.set(key, block);
    this.blocks.push(block);
    return block;
  }

  private settle(call: string, output: string, failed: boolean, at: number): void {
    const done = this.calls.get(call);
    if (done === undefined) {
      return;
    }
    done.output = output;
    done.failed = failed;
    done.running = false;
    done.until = at;
    if (shortName(done.name) === 'delegate' && !failed) {
      this.delegated(done, recordOf(parsed(output)));
    }
  }

  private delegated(call: Call, reply: Fields): void {
    const agent = textOrNull(reply.agent);
    const run = textOrNull(reply.run);
    if (agent === null || run === null) {
      return;
    }
    const input = recordOf(call.input);
    const title = textOrNull(input.title) ?? textOrNull(recordOf(recordOf(input.task).new).title) ?? textOrNull(reply.title) ?? call.title;
    this.withdraw(call);
    const block = this.subagent({ id: `delegated:${call.id}`, after: call.after, at: call.at }, `run:${run}`, title, 'Agent');
    block.to = { agent, run };
    block.state = 'done';
  }

  private withdraw(call: Call): void {
    const at = this.blocks.findIndex((block) => block.kind === 'work' && block.parts.includes(call));
    const block = this.blocks[at];
    if (block?.kind !== 'work') {
      return;
    }
    block.parts = block.parts.filter((part) => part !== call);
    if (block.parts.length === 0) {
      this.blocks.splice(at, 1);
    }
  }

  private failed(placed: Placed, text: string): void {
    const last = this.blocks.at(-1);
    if (last?.kind === 'line' && last.tone === 'error' && text.endsWith(last.text)) {
      this.blocks.pop();
    }
    this.line(placed, text, 'error');
  }

  private action(placed: Placed, body: Fields): void {
    const id = textOf(body.action);
    const brief = recordOf(body.brief);
    const steps = (Array.isArray(body.steps) ? body.steps : []).filter(isRecord).map((entry) => recordOf(entry.step));
    const seen = this.steps.get(id) ?? new Set<string>();
    this.steps.set(id, seen);
    for (const step of steps) {
      seen.add(textOf(step.type));
    }
    const last = steps.at(-1);
    if (last === undefined || (textOf(brief.kind) !== 'merge' && ![...seen].some((type) => NOTED.has(type)))) {
      return;
    }
    const known = this.actions.get(id);
    const block: ActionBlock = known ?? { ...placed, id: `action:${id}`, kind: 'action', action: id, text: textOf(brief.text), standing: 'done', error: null };
    if (known === undefined) {
      this.actions.set(id, block);
      this.blocks.push(block);
    }
    const settled = standingOf(last);
    block.standing = settled === 'done' && seen.has('approved') ? 'approved' : settled;
    block.error = textOrNull(last.error);
  }

  take(item: ThreadItem): void {
    const { body } = item;
    const placed: Placed = { id: item.item_id, after: item.after ?? item.position, at: item.at };
    const author = item.author ?? null;
    const text = textOf(body.text);
    switch (body.type) {
      case 'lead_message': {
        const from = SPEAKERS.get(body.route);
        if (from === undefined) {
          return;
        }
        this.blocks.push({
          ...messageOf(placed, from, author, answerText(text, textOrNull(body.in_reply_to))),
          message: textOrNull(body.message),
          inReplyTo: textOrNull(body.in_reply_to),
          question: readQuestion(body.question),
          pictures: picturesOf(body.attachments),
        });
        return;
      }
      case 'lead_report':
        this.blocks.push({
          ...placed,
          kind: 'report',
          author,
          completed: body.outcome === 'completed',
          text: textOf(body.summary),
        });
        return;
      case 'report':
        this.blocks.push({ ...placed, kind: 'report', author, completed: body.outcome === 'completed', text: textOf(body.summary) });
        return;
      case 'need':
        if (!isRecord(recordOf(body.need).settled)) {
          this.blocks.push({ ...placed, kind: 'need' });
        }
        return;
      case 'text':
        this.blocks.push({ ...messageOf(placed, 'agent', author, text), running: item.streaming === true });
        return;
      case 'post':
        this.blocks.push({ ...messageOf(placed, speakerOf(item.author), author, text), message: textOrNull(body.comment) });
        return;
      case 'task_opened':
        this.blocks.push({ ...placed, kind: 'ask', author, text: textOf(body.ask) });
        return;
      case 'progress':
        this.blocks.push(messageOf(placed, 'agent', author, textOf(body.note)));
        return;
      case 'evidence':
        this.line(placed, `Added evidence: ${oneLine(textOf(body.summary), NOTE_CHARS)}`);
        return;
      case 'review':
        this.line(placed, reviewed(body));
        return;
      case 'task_note':
        this.line(placed, noted(body), body.kind === 'merge_failed' ? 'error' : 'dim');
        return;
      case 'cannot_see':
        this.line(placed, `The reviewer cannot see the work: ${oneLine(textOf(body.what), NOTE_CHARS)}`, 'error');
        return;
      case 'thinking':
        if (text.trim() !== '') {
          this.part({ ...placed, type: 'thought', text, running: item.streaming === true });
        }
        return;
      case 'tool_call': {
        const call = textOf(body.call);
        const name = textOf(body.name);
        if (spawns(name)) {
          const input = recordOf(body.input);
          this.subagent(placed, call, textOrNull(input.description) ?? 'Subagent', textOrNull(input.subagent_type));
          return;
        }
        this.call(placed, call, name, body.input);
        return;
      }
      case 'tool_result':
        this.settle(textOf(body.call), textOf(body.output), body.is_error === true, item.at);
        return;
      case 'command': {
        const call = this.call(placed, textOf(body.call), 'command', { command: body.command });
        if (item.streaming !== true) {
          this.settle(textOf(body.call), textOf(body.output), body.is_error === true, item.at);
          return;
        }
        call.output = textOrNull(body.output);
        return;
      }
      case 'file_change': {
        this.call(placed, textOf(body.call), 'file_change', body.changes);
        if (item.streaming !== true) {
          this.settle(textOf(body.call), textOf(body.status), body.is_error === true, item.at);
        }
        return;
      }
      case 'subagent_start': {
        const block = this.subagent(placed, textOf(body.call), textOrNull(body.description) ?? 'Subagent', textOrNull(body.kind));
        block.title = textOrNull(body.description) ?? block.title;
        block.type = textOrNull(body.kind) ?? block.type;
        return;
      }
      case 'subagent_end': {
        const block = this.spawned.get(textOf(body.call));
        const how = recordOf(body.how);
        if (block !== undefined) {
          block.state = how.type === 'failed' ? 'failed' : 'done';
          block.summary = textOrNull(how.summary) ?? textOrNull(how.detail);
          block.until = item.at;
        }
        return;
      }
      case 'action':
        this.action(placed, body);
        return;
      case 'input':
        if (this.reading.given && body.kind !== 'initial_context' && text.trim() !== '') {
          this.blocks.push({ ...placed, kind: 'given', text });
        }
        return;
      case 'compaction':
        this.line(placed, 'Context compacted');
        return;
      case 'model_change':
        this.line(placed, `The model changed to ${textOf(body.model)}`);
        return;
      case 'warning':
        this.line(placed, oneLine(text, NOTE_CHARS));
        return;
      case 'error':
        this.line(placed, oneLine(textOf(body.detail), NOTE_CHARS), 'error');
        return;
      case 'turn_ended':
        this.stopRunning(item.at);
        if (recordOf(body.how).type === 'failed') {
          this.failed(placed, turnLine(body) ?? '');
          return;
        }
        this.line(placed, turnLine(body));
        return;
      default:
        return;
    }
  }

  private stopRunning(at: number): void {
    for (const call of this.calls.values()) {
      if (call.running) {
        call.running = false;
        call.until = at;
      }
    }
  }
}

export function blocksOfThread(items: ThreadItem[], reading: Reading = { given: false }): Block[] {
  const builder = new Builder(reading);
  for (const item of items) {
    builder.take(item);
  }
  return builder.blocks;
}

export type Turn = { working: boolean; since: number | null };

export function turnOf(items: ThreadItem[]): Turn | null {
  for (let index = items.length - 1; index >= 0; index--) {
    const { body, at } = items[index];
    if (body.type === 'turn_ended') {
      return { working: false, since: null };
    }
    if (body.type === 'turn_started') {
      return { working: true, since: at };
    }
  }
  return null;
}

export function runningWork(blocks: Block[]): string | null {
  const last = blocks.findLast((block) => block.kind === 'work' || block.kind === 'subagent');
  if (last?.kind === 'subagent') {
    return last.state === 'running' ? 'Waiting on a subagent' : null;
  }
  const part = last?.parts.findLast((held) => held.running);
  if (part === undefined) {
    return null;
  }
  return part.type === 'thought' ? 'Thinking' : part.doing;
}

export type WorkSummary = { text: string; failures: number; added: number; removed: number };

export function summaryOf({ parts }: WorkBlock): WorkSummary {
  const calls = parts.filter((part) => part.type === 'call');
  const edits = calls.flatMap((call) => (call.failed ? [] : call.edits));
  const files = new Set(edits.map((edit) => edit.path)).size;
  const ran = `${calls.length} ${calls.length === 1 ? 'command' : 'commands'}`;
  const changed = `Changed ${files} ${files === 1 ? 'file' : 'files'}`;
  const text = calls.length === 0 ? 'Thought' : files === 0 ? `Ran ${ran}` : `${changed} and ran ${ran}`;
  return {
    text,
    failures: calls.filter((call) => call.failed).length,
    added: edits.reduce((sum, edit) => sum + edit.added, 0),
    removed: edits.reduce((sum, edit) => sum + edit.removed, 0),
  };
}
