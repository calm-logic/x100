import type { ChatOverview, CommitDiff, ComputerInfo, DiffLine, FileDiff, History, MergeDiff, Project, RunRow, SpecList, TaskRow, ThreadItem, ToolRow, ToolUsage } from '../../src/gateway/protocol';
import { FIXTURE_PROJECTS } from '../standin-gateway/fixtures';

const NOW = Date.now();
const MINUTE = 60_000;
const ago = (minutes: number) => NOW - minutes * MINUTE;
const [FERNLEAF, HARBOUR] = FIXTURE_PROJECTS;

export const LEAD = { agent: 'agt_lead', run: 'run_lead' };
export const WORKER = { agent: 'agt_1', run: 'run_1' };

const named = (index: number, name: string, more: Partial<Project>): Project => ({
  agents: 1,
  archived: false,
  dir: `/fixture/${index}`,
  live: false,
  name,
  project: `prj_${String(index).padStart(26, '0')}`,
  ...more,
});

export const PROJECTS: Project[] = [
  { ...FERNLEAF, name: 'Fernleaf', last: { at: ago(2), by_builder: false, text: 'Should the **old format** keep working?' } },
  { ...HARBOUR, name: 'Harbour', last: { at: ago(64), by_builder: false, text: 'The gallery loads in 0.8 s now. `T-012` is merged.' } },
  named(3, 'Atlas maps', { live: true, last: { at: ago(9), by_builder: true, text: 'Use the smaller tiles on phones' } }),
  named(4, 'Invoice tools', { paused: true, last: { at: ago(60 * 26), by_builder: false, text: 'Paused before the export. The totals match the ledger.' } }),
  named(5, 'Field notes', { last: { at: ago(60 * 24 * 12), by_builder: false, text: 'Shipped. Nothing is left to do.' } }),
  named(6, 'New idea', {}),
  named(7, 'Old site', { archived: true, last: { at: ago(60 * 24 * 90), by_builder: false, text: 'Archived.' } }),
];

export const MAC_PROJECTS: Project[] = [
  named(11, 'Mac build', { live: true, last: { at: ago(5), by_builder: false, text: 'The app is signed. Which certificate should the store build use?' } }),
  named(12, 'Icon set', { last: { at: ago(60 * 5), by_builder: true, text: 'Try the darker blue' } }),
];

export const MAC: ComputerInfo = {
  computer: 'cmp_1',
  name: 'Studio Mac',
  gateway: 'wss://mac.example:8443',
  fingerprint: Array.from({ length: 32 }, () => 'AB').join(':'),
  reachable: true,
};

const item = (position: number, minutes: number, body: ThreadItem['body'], more: Partial<ThreadItem> = {}): ThreadItem => ({
  item_id: `row:${position}`,
  position,
  at: ago(minutes),
  body,
  ...more,
});

export function message(position: number, at: number, route: string, text: string, more: object = {}): ThreadItem {
  return { item_id: `message:msg_${position}`, position, at, body: { type: 'lead_message', message: `msg_${position}`, route, text, ...more } };
}

const PLAN = [
  'The parser stops at the last newline, so a file without one loses its final row.',
  '',
  '## Plan',
  '1. Read `src/parse.rs` and the **failing test**',
  '2. Fix the loop in T-004',
  '   - keep the old format readable',
  '3. Run the checks',
  '',
  '```rust',
  'pub fn rows(text: &str) -> impl Iterator<Item = Row> + \'_ {',
  '    // a file may end without a newline',
  '    text.split(\'\\n\').filter(|line| !line.is_empty()).map(Row::read)',
  '}',
  '```',
  '',
  '| Case | Before | After |',
  '|---|---|---|',
  '| Ends with a newline | 12 rows | 12 rows |',
  '| Ends without one | 11 rows | 12 rows |',
].join('\n');

export const QUESTION = {
  header: 'Old format',
  options: [
    { label: 'Keep it', description: 'Both formats are read', recommended: true },
    { label: 'Drop it', description: 'Old files stop opening' },
  ],
};

export const LEAD_SAID: ThreadItem[] = [
  message(10, ago(48), 'builder_to_lead', 'The parser drops the last line of some files. Can you fix it?'),
  message(20, ago(46), 'lead_to_builder', PLAN),
  { ...item(30, 21, { type: 'lead_report', outcome: 'completed', summary: 'The parser keeps the last line. **12 tests pass** and the old files still open.', seq: 30, task: 'tsk_4' }, { author: 'Parser' }) },
  message(40, ago(20), 'builder_to_lead', 'Good. Now make it fast on large files.'),
  message(50, ago(2), 'lead_to_builder', 'Reading in blocks is 6 times faster, but it needs a new index at the end of each file.\n\nShould the old format keep working?', {
    question: QUESTION,
  }),
];

const call = (position: number, after: number, minutes: number, name: string, input: unknown, output: string | null, isError = false): ThreadItem[] => [
  item(position, minutes, { type: 'tool_call', call: `call_${position}`, name, input }, { after }),
  ...(output === null ? [] : [item(position + 1, minutes - 0.2, { type: 'tool_result', call: `call_${position}`, output, is_error: isError }, { after })]),
];

export const LEAD_WORK: ThreadItem[] = [
  item(1, 48, { type: 'turn_started' }, { after: 10 }),
  item(2, 47.8, { type: 'thinking', text: 'The last line has no newline, so the loop may never emit it.' }, { after: 10 }),
  ...call(3, 10, 47.6, 'Read', { file_path: 'src/parse.rs' }, 'pub fn rows(text: &str)'),
  ...call(5, 10, 47.4, 'Grep', { pattern: 'fn rows' }, 'src/parse.rs:14'),
  ...call(7, 10, 47, 'Bash', { command: 'cargo test parser' }, 'test reads_the_last_line ... FAILED\n\nassertion `left == right` failed\n  left: 11\n right: 12', true),
  ...call(9, 20, 45, 'mcp__x100__delegate', { title: 'Keep the last line' }, JSON.stringify({ agent: WORKER.agent, run: WORKER.run, title: 'Keep the last line' })),
  item(11, 45, { type: 'turn_ended', how: { type: 'completed' } }, { after: 20 }),
  item(12, 19, { type: 'turn_started' }, { after: 40 }),
  ...call(13, 40, 18, 'Edit', { file_path: 'src/parse.rs', old_string: 'for line in text.lines() {\n    rows.push(Row::read(line));\n}', new_string: 'for block in Blocks::new(file) {\n    rows.extend(block?.rows());\n}\nindex.write(&mut file)?;' }, 'ok'),
  ...call(15, 40, 12, 'Bash', { command: 'cargo bench --bench parse' }, 'parse/large   time: [41.2 ms 41.9 ms 42.8 ms]\n              change: [-83.4% -83.1% -82.7%]'),
  item(17, 11, { type: 'subagent_start', call: 'sub_1', description: 'Check every reader of the old format', kind: 'Explore' }, { after: 40 }),
  item(18, 8, { type: 'subagent_end', call: 'sub_1', how: { type: 'completed', summary: 'Three readers found.' } }, { after: 40 }),
  item(19, 0.8, { type: 'turn_ended', how: { type: 'completed' } }, { after: 50 }),
];

export const WORKER_ROWS: ThreadItem[] = [
  item(1, 45, { type: 'input', kind: 'message', text: 'Keep the last line of a file that ends without a newline. Files that end with one must read as before.' }),
  item(2, 45, { type: 'turn_started' }),
  ...call(3, 3, 44, 'Read', { file_path: 'src/parse.rs' }, 'pub fn rows(text: &str)'),
  item(5, 43, { type: 'text', text: 'The loop only emits a row when it meets a newline. I will emit the rest after the loop.' }),
  ...call(6, 6, 42, 'Edit', { file_path: 'src/parse.rs', old_string: '    rows\n}', new_string: '    if !rest.is_empty() {\n        rows.push(Row::read(rest));\n    }\n    rows\n}' }, 'ok'),
  ...call(8, 8, 41, 'Bash', { command: 'cd crates/parse && cargo test --workspace --all-targets' }, 'test result: ok. 12 passed; 0 failed'),
  item(10, 40, { type: 'action', action: 'act_7', brief: { kind: 'command', text: 'Push the branch to origin' }, steps: [{ step: { type: 'held' } }, { step: { type: 'approved' } }, { step: { type: 'done' } }] }),
  item(11, 1, { type: 'text', text: 'All 12 tests pass. Now the benchmark, to be sure that small files are not slower.' }),
  ...call(12, 12, 0.6, 'Bash', { command: 'cargo bench --bench parse -- small' }, null),
];

export const TASK_ROWS: ThreadItem[] = [
  item(1, 45, { type: 'task_opened', ask: 'Keep the last line of a file that ends without a newline.\n\n- Files that end with one read as before\n- Add a test for both' }, { author: 'Lead' }),
  item(2, 44, { type: 'progress', note: 'Found the loop that drops it. T-003 has the same fault.' }, { author: 'Parser' }),
  item(3, 30, { type: 'post', comment: 'cmt_1', text: 'Please check the Windows line endings too.' }, { author: 'builder' }),
  item(4, 28, { type: 'post', comment: 'cmt_2', text: 'They read correctly. I added `reads_crlf`.' }, { author: 'Parser' }),
  item(5, 22, { type: 'evidence', summary: '12 tests pass' }, { author: 'Parser' }),
  item(6, 21, { type: 'report', outcome: 'completed', summary: 'The parser keeps the last line in both cases.' }, { author: 'Parser' }),
  item(7, 20, { type: 'review', verdict: 'accept' }, { author: 'Lead' }),
  item(8, 19, { type: 'action', action: 'act_2', brief: { kind: 'merge', text: 'Merge the work on T-004 into main' }, steps: [{ step: { type: 'held' } }] }),
];

const task = (number: number, title: string, more: Partial<TaskRow>): TaskRow => ({
  task: `tsk_${number}`,
  number,
  title,
  level: 'task',
  parent: null,
  status: 'open',
  state: 'Open',
  live: false,
  priority: 'normal',
  conversation: null,
  assignee: null,
  assignee_name: null,
  opened: ago(number * 40),
  done: null,
  note: null,
  needs_you: 0,
  comments: 0,
  ...more,
});

export const TASKS: TaskRow[] = [
  task(1, 'Read every export format', { level: 'epic', status: 'in_progress', state: 'In progress', live: true }),
  task(4, 'Keep the last line', { parent: 'tsk_1', status: 'in_review', state: 'Waiting for your review', needs_you: 1, assignee: WORKER.agent, assignee_name: 'Parser', comments: 2 }),
  task(5, 'Read large files in blocks and write an index at the end of each one', { parent: 'tsk_1', status: 'in_progress', state: 'In progress', live: true, priority: 'urgent', assignee: 'agt_2', assignee_name: 'Speed' }),
  task(6, 'Name the row that cannot be read', { parent: 'tsk_1', status: 'open', state: 'Open' }),
  task(2, 'Publish the reader as a package', { status: 'pending', state: 'Waiting on T-001' }),
  task(3, 'Set up the repository', { status: 'done', state: 'Done', done: ago(300), assignee_name: 'Setup' }),
  task(7, 'Support XML', { status: 'cancelled', state: 'Cancelled', done: ago(200) }),
];

const run = (id: string, agent: string, name: string, title: string, more: Partial<RunRow> & { purpose?: 'lead' | 'work' | 'review'; task?: string }): RunRow => {
  const { purpose = 'work', task: of, ...row } = more;
  return { run: { id, agent, purpose, task: of }, name, title, phase: 'working', lease: { model: 'claude-sonnet-5-6', effort: 'high' }, opened: ago(45), active: ago(1), ended: null, ...row };
};

export const RUNS: RunRow[] = [
  run(LEAD.run, LEAD.agent, 'Lead', 'Project lead', { purpose: 'lead', phase: 'warm', lease: { model: 'claude-opus-5-6', effort: 'high' }, active: ago(2) }),
  run(WORKER.run, WORKER.agent, 'Parser', 'Keep the last line', { task: 'tsk_4' }),
  run('run_2', 'agt_2', 'Speed', 'Read large files in blocks', { task: 'tsk_5', lease: { model: 'gpt-6-codex', effort: 'medium' }, active: ago(0.3) }),
  run('run_3', 'agt_3', 'Reviewer', 'Review T-004', { purpose: 'review', task: 'tsk_4', phase: 'waiting', lease: { model: 'gemini-4-pro', effort: 'high' }, active: ago(6) }),
  run('run_4', 'agt_4', 'Setup', 'Set up the repository', { task: 'tsk_3', phase: 'ended', active: ago(300), ended: ago(300) }),
  run('run_5', 'agt_5', 'Speed', 'First try at blocks', { task: 'tsk_5', phase: 'failed', active: ago(120), ended: ago(120) }),
];

const offer = (provider: string, provider_label: string, model: string, label: string, short_label: string): ChatOverview['models'][number] => ({
  provider,
  provider_label,
  model,
  label,
  short_label,
  efforts: ['low', 'medium', 'high', 'max'],
});

export const OVERVIEW: ChatOverview = {
  lead: LEAD.agent,
  run: LEAD.run,
  phase: 'warm',
  pick: { model: 'claude-opus-5-6', effort: 'high' },
  models: [
    offer('claude', 'Claude', 'claude-opus-5-6', 'Claude Opus 5.6', 'Opus 5.6'),
    offer('claude', 'Claude', 'claude-sonnet-5-6', 'Claude Sonnet 5.6', 'Sonnet 5.6'),
    offer('openai', 'OpenAI', 'gpt-6-codex', 'GPT-6 Codex', 'GPT-6 Codex'),
    offer('antigravity', 'Google', 'gemini-4-pro', 'Gemini 4 Pro', 'Gemini 4 Pro'),
  ],
  efforts: ['low', 'medium', 'high', 'max'],
  conversations: [
    { target: 'primary', title: 'Fix the parser' },
    { target: { thread: 'msg_60' }, title: 'Release notes' },
  ],
  messages: [['msg_60', 'msg_60']],
  turns: [],
  narration: [],
  held_back: [],
};

const lines = (text: string, from: number): DiffLine[] => {
  let before = from;
  let after = from;
  return text.split('\n').map((line) => {
    const kind = line.startsWith('+') ? 'added' : line.startsWith('-') ? 'removed' : 'context';
    return { kind, old: kind === 'added' ? null : before++, new: kind === 'removed' ? null : after++, text: line.slice(1) };
  });
};

const FILES: FileDiff[] = [
  {
    path: 'crates/parse/src/parse.rs',
    old_path: null,
    status: 'modified',
    body: {
      hunks: [
        {
          old_start: 12,
          new_start: 12,
          header: 'pub fn rows(text: &str) -> Vec<Row>',
          lines: lines(
            [
              ' pub fn rows(text: &str) -> Vec<Row> {',
              '     let mut rows = Vec::new();',
              '-    for line in text.lines_with_newline() {',
              '-        rows.push(Row::read(line));',
              '+    let mut rest = text;',
              "+    while let Some((line, after)) = rest.split_once('\\n') {",
              '+        rows.push(Row::read(line.trim_end_matches("\\r")).with_source(line, text.len() - rest.len()));',
              '+        rest = after;',
              '     }',
              '+    if !rest.is_empty() {',
              '+        rows.push(Row::read(rest));',
              '+    }',
              '     rows',
              ' }',
            ].join('\n'),
            12,
          ),
        },
      ],
    },
  },
  {
    path: 'crates/parse/tests/last_line.rs',
    old_path: null,
    status: 'added',
    body: {
      hunks: [
        {
          old_start: 0,
          new_start: 1,
          header: '',
          lines: lines(['+#[test]', '+fn reads_the_last_line() {', '+    assert_eq!(rows("a\\nb").len(), 2);', '+    assert_eq!(rows("a\\nb\\n").len(), 2);', '+}'].join('\n'), 1),
        },
      ],
    },
  },
  { path: 'assets/sample.png', old_path: null, status: 'modified', body: 'binary' },
];
const CHANGED = [
  { path: FILES[0].path, old_path: null, status: 'modified' as const, added: 7, removed: 2, page: 0 },
  { path: FILES[1].path, old_path: null, status: 'added' as const, added: 5, removed: 0, page: 0 },
  { path: FILES[2].path, old_path: null, status: 'modified' as const, added: null, removed: null, page: 0 },
];

const id = (index: number) => String(index).repeat(40).slice(0, 40);
const SUBJECTS = ['Keep the last line of a file without a newline', 'Read large files in blocks', 'Name the row that cannot be read', 'Set up the repository'];

export const HISTORY: History = {
  head: id(1),
  skip: 0,
  more: false,
  commits: SUBJECTS.map((subject, index) => ({ commit: id(index + 1), parents: [], author: index === 3 ? 'Setup' : 'Parser', at: ago(20 + index * 170), subject })),
};

export const COMMIT: CommitDiff = {
  base: id(2),
  changed: CHANGED,
  files: FILES,
  page: 0,
  pages: 1,
  commit: HISTORY.commits[0],
  message: `${SUBJECTS[0]}\n\nThe loop only emitted a row when it met a newline.`,
  total: { files: 3, added: 12, removed: 2 },
};

export const MERGE: MergeDiff = { base: id(2), changed: CHANGED, files: FILES, page: 0, pages: 1, task: 'tsk_4', commit: id(1) };

export const SPECS: SpecList = {
  commit: id(1),
  dir: 'specs',
  files: [
    { path: 'specs/format.md', headings: [{ level: 1, text: 'File format', anchor: 'file-format', tasks: ['tsk_4'] }] },
    { path: 'specs/speed.md', headings: [{ level: 1, text: 'Speed on large files', anchor: 'speed', tasks: [] }] },
  ],
};
export const SPEC_TEXT = `# File format\n\nEach file is a list of rows, one on each line.\n\n## The last line\n\nA file may end without a newline. Its last line is still a row, see T-004.\n\n- [x] Read \`\\n\` and \`\\r\\n\`\n- [ ] Name the row that cannot be read\n\n> A file with no rows is valid.\n`;

const used = (name: string, calls: number, carried: number): ToolRow => ({ name, calls, result_tokens: Math.round(carried / 30), carried_tokens: carried, trimmed: 0 });
export const USAGE: ToolUsage = {
  input_tokens: 18_420_000,
  total: used('all', 412, 9_300_000),
  by_tool: [used('Bash', 186, 5_100_000), used('Read', 121, 2_700_000), used('mcp__x100__wait', 44, 610_000), used('Edit', 61, 88_000)],
  by_program: [used('cargo', 92, 3_900_000), used('rg', 51, 740_000), used('git', 43, 310_000)],
};
