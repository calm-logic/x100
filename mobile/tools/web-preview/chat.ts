import type { Notification } from '../../src/gateway/jsonRpc';
import type { SendChat, ThreadItem } from '../../src/gateway/protocol';

const SUBSCRIPTION = 1;
const REPLY_MS = 1500;
const STARTED = 1_798_430_000_000;

const PLAN = [
  '[fixture] Here is the plan:',
  '',
  '## Steps',
  '1. Read `src/main.rs` and the **failing test**',
  '2. Fix the parser',
  '   - keep the old format readable',
  '3. Run the checks',
  '',
  '```sh',
  'cargo test --workspace --all-targets -- --nocapture parser::reads_the_old_format',
  '```',
].join('\n');

function message(position: number, route: string, text: string, more: object = {}): ThreadItem {
  const body = { type: 'lead_message', message: `msg_${position}`, route, text, ...more };
  return { item_id: `message:msg_${position}`, position, at: STARTED + position * 60_000, body };
}

const FIXTURE: ThreadItem[] = [
  message(1, 'builder_to_lead', '[fixture] The parser drops the last line. Can you fix it?'),
  message(2, 'lead_to_builder', PLAN),
  { item_id: 'report:3', position: 3, at: STARTED + 180_000, body: { type: 'lead_report', outcome: 'completed', summary: '[fixture] The parser keeps the last line. **12 tests pass.**' } },
  { item_id: 'need:4', position: 4, at: STARTED + 240_000, streaming: true, body: { type: 'need', need: { waiting: {} } } },
  message(5, 'lead_to_builder', '[fixture] Should the old format keep working?', {
    question: {
      header: 'Old format',
      options: [
        { label: 'Keep it', description: 'Both formats are read', recommended: true },
        { label: 'Drop it', description: 'Old files stop opening' },
      ],
    },
  }),
];

export class PreviewChat {
  private readonly rows: ThreadItem[];

  constructor(
    variant: string,
    private readonly notify: (notification: Notification) => void,
  ) {
    this.rows = variant === 'empty' ? [] : [...FIXTURE];
  }

  answer(method: string, params: unknown): unknown {
    if (method === 'threads.read') {
      return { slice: { rows: this.rows, cursor: this.rows.length || undefined, more: false } };
    }
    if (method === 'threads.subscribe') {
      return { subscription: SUBSCRIPTION };
    }
    if (method === 'unsubscribe') {
      return {};
    }
    if (method === 'chat.send') {
      return this.send(params as SendChat);
    }
    return null;
  }

  private send({ body, in_reply_to }: SendChat): unknown {
    const sent = this.add('builder_to_lead', body, in_reply_to === null ? {} : { in_reply_to });
    setTimeout(() => this.add('lead_to_builder', `[fixture] Got it: ${body}`), REPLY_MS);
    return { message: sent.body.message, granted: [] };
  }

  private add(route: string, text: string, more: object = {}): ThreadItem {
    const row = message(this.rows.length + 1, route, text, more);
    this.rows.push(row);
    this.notify({ method: 'threads.rows', params: { subscription: SUBSCRIPTION, rows: [row] } });
    return row;
  }
}
