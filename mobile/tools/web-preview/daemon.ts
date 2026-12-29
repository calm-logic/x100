import type { Notification } from '../../src/gateway/jsonRpc';
import type { CreateProject, PostComment, Project, ReadFile, ReadThread, SendChat, SubscribeThread, TaskEdit, ThreadAddress, ThreadItem, UploadImagePart } from '../../src/gateway/protocol';
import { bytesIn, PHOTO_TYPE } from '../../src/photos/image';
import * as world from './world';

const REPLY_MS = 1500;
const WORK_MS = 5000;
const ANSWERED_ELSEWHERE_MS = 6000;

type Followed = { id: number; thread: string };

function threadName(thread: ThreadAddress): string {
  return typeof thread === 'string' ? thread : [thread.run, thread.call].filter(Boolean).join('/');
}

export class PreviewDaemon {
  private readonly threads: Map<string, ThreadItem[]>;
  private readonly followed: Followed[] = [];
  private tasks = world.TASKS;
  private overview = world.OVERVIEW;
  readonly created: Project[] = [];
  private readonly images: string[] = [];
  private arriving = '';
  private readonly fresh: PreviewDaemon;

  constructor(
    private readonly variant: string,
    private readonly notify: (notification: Notification) => void,
  ) {
    const empty = variant === 'empty';
    this.fresh = empty ? this : new PreviewDaemon('empty', notify);
    this.threads = new Map([
      ['lead', empty ? [] : world.LEAD_SAID.filter(({ body }) => variant !== 'asks' || body.question === undefined)],
      [world.LEAD.run, empty ? [] : [...world.LEAD_WORK]],
      [world.WORKER.run, [...world.WORKER_ROWS]],
      ['tsk_4', [...world.TASK_ROWS]],
    ]);
    if (variant === 'working') {
      this.add(world.LEAD.run, { type: 'turn_started' }, 50);
      this.add(world.LEAD.run, { type: 'tool_call', call: 'call_live', name: 'Bash', input: { command: 'cargo test --workspace' } }, 50);
    }
  }

  answer(method: string, params: unknown): unknown {
    const { project } = params as { project?: string };
    if (this.created.some((made) => made.project === project)) {
      return this.fresh.answer(method, { ...(params as object), project: undefined });
    }
    switch (method) {
      case 'chat.overview':
        return this.variant === 'empty' ? { ...this.overview, run: null, phase: null, conversations: [] } : this.overview;
      case 'tasks.list':
        return { tasks: this.variant === 'empty' ? [] : this.tasks };
      case 'runs.list':
        return { runs: this.variant === 'empty' ? [] : world.RUNS };
      case 'git.history':
        return world.HISTORY;
      case 'git.commit':
        return world.COMMIT;
      case 'merges.diff':
        return world.MERGE;
      case 'specs.list':
        return world.SPECS;
      case 'specs.read':
        return { commit: world.SPECS.commit, path: 'specs/format.md', text: world.SPEC_TEXT };
      case 'usage.tools':
        return world.USAGE;
      case 'threads.read':
        return this.read(params as ReadThread);
      case 'threads.subscribe':
        return this.follow(params as SubscribeThread);
      case 'chat.send':
        return this.send(params as SendChat);
      case 'files.upload_image_part':
        return this.takeImage(params as UploadImagePart);
      case 'files.read':
        return this.readImage(params as ReadFile);
      case 'comments.post':
        return this.comment(params as PostComment);
      case 'tasks.update':
        return this.edit((params as { items: TaskEdit[] }).items);
      case 'projects.create':
        return this.create(params as CreateProject);
      case 'agents.interrupt_turn':
        this.add(world.LEAD.run, { type: 'turn_ended', how: { type: 'interrupted' } }, 90);
        return {};
      case 'projects.pause':
      case 'projects.stop':
      case 'unsubscribe':
        return {};
      default:
        return null;
    }
  }

  private rows(thread: ThreadAddress): ThreadItem[] {
    const name = threadName(thread);
    const known = this.threads.get(name) ?? [];
    this.threads.set(name, known);
    return known;
  }

  private read({ thread, after = 0, limit }: ReadThread): unknown {
    const all = this.rows(thread);
    const later = all.filter((row) => row.position > after);
    const rows = later.slice(0, limit);
    const info = typeof thread === 'string' ? null : { key: thread, state: 'running', entries: all.at(-1)?.position ?? 0, model: 'claude-sonnet-5-6', effort: 'high' };
    return { info, slice: { rows, cursor: rows.at(-1)?.position ?? (after || undefined), more: later.length > limit } };
  }

  private follow({ thread }: SubscribeThread): unknown {
    const id = this.followed.length + 1;
    this.followed.push({ id, thread: threadName(thread) });
    return { subscription: id };
  }

  private push(thread: string, row: ThreadItem): void {
    this.threads.get(thread)?.push(row);
    for (const { id } of this.followed.filter((held) => held.thread === thread)) {
      this.notify({ method: 'threads.rows', params: { subscription: id, rows: [row] } });
    }
  }

  private next(thread: string): number {
    return (this.threads.get(thread)?.at(-1)?.position ?? 0) + 1;
  }

  private add(thread: string, body: ThreadItem['body'], after?: number, author?: string): void {
    const position = this.next(thread);
    this.push(thread, { item_id: `${thread}:${position}`, position, at: Date.now(), after, author, body });
  }

  private takeImage({ name, size, offset, data }: UploadImagePart): unknown {
    this.arriving = offset === 0 ? data : this.arriving + data;
    if (bytesIn(this.arriving) < size) {
      return { file: null };
    }
    this.images.push(this.arriving);
    return { file: { id: `fil_${this.images.length}`, name, media_type: PHOTO_TYPE, size } };
  }

  private readImage({ file }: ReadFile): unknown {
    const data = this.images[Number(file.slice('fil_'.length)) - 1];
    return { file: { id: file, name: 'photo.jpg', media_type: PHOTO_TYPE, size: bytesIn(data) }, data };
  }

  private send({ body, attachments, in_reply_to, target, pick }: SendChat): unknown {
    const position = this.next('lead') + 10;
    const sent = `msg_${position}`;
    if (pick !== undefined) {
      this.overview = { ...this.overview, pick };
    }
    if (target === 'new') {
      this.overview = {
        ...this.overview,
        conversations: [...this.overview.conversations, { target: { thread: sent }, title: body.slice(0, 40) }],
        messages: [...this.overview.messages, [sent, sent], [`msg_${position + 5}`, sent]],
      };
    }
    this.push('lead', world.message(position, Date.now(), 'builder_to_lead', body, { attachments, ...(in_reply_to === null ? {} : { in_reply_to }) }));
    this.add(world.LEAD.run, { type: 'turn_started' }, position);
    this.add(world.LEAD.run, { type: 'tool_call', call: `call_${position}`, name: 'Bash', input: { command: 'cargo test --workspace' } }, position);
    setTimeout(() => this.add(world.LEAD.run, { type: 'tool_result', call: `call_${position}`, output: 'ok' }, position), REPLY_MS);
    setTimeout(() => {
      this.add(world.LEAD.run, { type: 'turn_ended', how: { type: 'completed' } }, position);
      this.push('lead', world.message(position + 5, Date.now(), 'lead_to_builder', `Done: ${body}`, this.variant === 'asks' ? { question: world.QUESTION } : {}));
      if (this.variant === 'asks') {
        setTimeout(() => this.push('lead', world.message(position + 6, Date.now(), 'builder_to_lead', 'free-form: Only until June', { in_reply_to: `msg_${position + 5}` })), ANSWERED_ELSEWHERE_MS);
      }
    }, WORK_MS);
    return { message: sent, granted: [] };
  }

  private comment({ on, body }: PostComment): unknown {
    this.add(on, { type: 'post', comment: `cmt_${Date.now()}`, text: body }, undefined, 'builder');
    return { comment: 'cmt_9' };
  }

  private edit(items: TaskEdit[]): unknown {
    for (const { task, priority, state } of items) {
      this.tasks = this.tasks.map((row) => {
        if (row.task !== task) {
          return row;
        }
        const moved = state === 'cancel' ? { status: 'cancelled' as const, state: 'Cancelled' } : state === 'reopen' ? { status: 'open' as const, state: 'Open' } : {};
        return { ...row, ...moved, priority: priority ?? row.priority };
      });
    }
    return items.map(({ task }) => ({ task }));
  }

  private create({ source }: CreateProject): unknown {
    const project = `prj_new${this.created.length}`;
    this.created.push({ agents: 0, archived: false, dir: '', live: false, name: source.kind === 'new' ? source.name : source.repo, project });
    return { project };
  }
}
