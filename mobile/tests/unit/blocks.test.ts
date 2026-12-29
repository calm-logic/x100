import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { ThreadItem } from '../../src/gateway/protocol';
import { blocksOfThread, runningWork, summaryOf, turnOf, type ActionBlock, type ReportBlock, type SubagentBlock, type WorkBlock } from '../../src/thread/blocks';
import { callInput, callOutput, callTitle, doing, editsOf } from '../../src/thread/calls';
import { item, said } from '../support/threadDaemon';

function call(position: number, name: string, input: unknown, output?: string, isError = false): ThreadItem[] {
  const asked = item(position, { type: 'tool_call', call: `c${position}`, name, input });
  return output === undefined ? [asked] : [asked, item(position + 1, { type: 'tool_result', call: `c${position}`, output, is_error: isError })];
}

function workOf(items: ThreadItem[]): WorkBlock {
  const [block] = blocksOfThread(items);
  assert.equal(block?.kind, 'work');
  return block as WorkBlock;
}

describe('work', () => {
  it('counts all commands together, and only the files that changed', () => {
    const edit = (path: string) => ({ file_path: path, old_string: 'a', new_string: 'b\nc' });
    const block = workOf([
      ...call(1, 'Edit', edit('x.rs'), 'ok'),
      ...call(3, 'Edit', edit('x.rs'), 'ok'),
      ...call(5, 'Edit', edit('y.rs'), 'no match', true),
      ...call(7, 'Bash', { command: 'ls' }, 'x.rs'),
    ]);
    assert.deepEqual(summaryOf(block), { text: 'Changed 1 file and ran 4 commands', failures: 1, added: 4, removed: 2 });
  });

  it('keeps text between two stretches of work', () => {
    const kinds = blocksOfThread([...call(1, 'Bash', { command: 'a' }, ''), item(3, { type: 'text', text: 'then' }), ...call(4, 'Bash', { command: 'b' }, '')]).map((block) => block.kind);
    assert.deepEqual(kinds, ['work', 'message', 'work']);
  });

  it('says what runs now, and nothing once the turn has ended', () => {
    const running = [item(1, { type: 'turn_started' }), ...call(2, 'Bash', { command: 'cd /x && RUST_LOG=1 cargo test' })];
    assert.equal(runningWork(blocksOfThread(running)), 'Running cargo');
    assert.equal(turnOf(running)?.working, true);
    const ended = [...running, item(9, { type: 'turn_ended', how: { type: 'interrupted' } })];
    assert.equal(runningWork(blocksOfThread(ended)), null);
    assert.equal(turnOf(ended)?.working, false);
    assert.equal(turnOf([item(1, { type: 'text', text: 'a' })]), null);
  });

  it('opens a delegated agent and a subagent', () => {
    const [delegated, started] = blocksOfThread([
      ...call(1, 'mcp__x100__delegate', { title: 'Fix it' }, JSON.stringify({ agent: 'agt_2', run: 'run_2' })),
      item(3, { type: 'subagent_start', call: 'sub', description: 'Look', kind: 'Explore' }),
      item(4, { type: 'subagent_end', call: 'sub', how: { type: 'failed', detail: 'no' } }),
    ]).filter((block): block is SubagentBlock => block.kind === 'subagent');
    assert.deepEqual([delegated.title, delegated.to], ['Fix it', { agent: 'agt_2', run: 'run_2' }]);
    assert.deepEqual([started.title, started.state, started.call], ['Look', 'failed', 'sub']);
  });

  it('shows a delegated task once, by its title, and no id', () => {
    const task = { new: { title: 'Write the page', ask: 'One page.' } };
    const blocks = blocksOfThread([
      ...call(1, 'mcp__x100__delegate', { name: 'Tech', task }, JSON.stringify({ agent: 'agt_2', run: 'run_2' })),
      ...call(3, 'mcp__x100__wait', { task: 'tsk_01MAYY87N3GZRGVX46D63JMJ8F' }, 'ok'),
    ]);
    assert.deepEqual(blocks.map((block) => (block.kind === 'subagent' ? block.title : block.kind)), ['Write the page', 'work']);
    assert.equal(callTitle('mcp__x100__wait', { task: 'tsk_01MAYY87N3GZRGVX46D63JMJ8F' }), 'Waited for updates');
    assert.equal(callTitle('mcp__x100__task', { raise: { title: 'A page' } }), 'Opened a task A page');
  });

  it('says once why a turn failed', () => {
    const blocks = blocksOfThread([item(1, { type: 'error', detail: 'no model' }), item(2, { type: 'turn_ended', how: { type: 'failed', detail: 'no model' } })]);
    assert.deepEqual(blocks.map((block) => block.kind === 'line' && block.text), ['The turn failed: no model']);
  });

  it('shows an action that asked the builder, and not one that never did', () => {
    const action = (id: string, ...types: string[]) =>
      item(1, { type: 'action', action: id, brief: { kind: 'command', text: 'push' }, steps: types.map((type) => ({ step: { type } })) }, { item_id: id });
    const blocks = blocksOfThread([action('a', 'held'), action('b', 'started', 'done'), action('c', 'held', 'approved', 'done')]) as ActionBlock[];
    assert.deepEqual(blocks.map(({ action: id, standing }) => [id, standing]), [['a', 'waiting'], ['c', 'approved']]);
  });

  it('skips a row of a kind it does not know', () => {
    assert.deepEqual(blocksOfThread([item(1, { type: 'something_new' })]), []);
  });
});

describe('calls', () => {
  it('names a call by its command, its file or what it asks', () => {
    assert.equal(callTitle('exec_command', { cmd: ['bash', '-lc', 'cargo  test'] }), 'cargo test');
    assert.equal(callTitle('Read', { file_path: 'a.rs' }), 'Read a.rs');
    assert.equal(callTitle('mcp__x100__comment', { on: 'tsk_1', body: 'Done' }), 'Commented on a task Done');
    assert.equal(doing('Grep', {}), 'Searching');
  });

  it('writes structured input and output as text, never as JSON', () => {
    assert.equal(callInput('mcp__x100__tasks', { state: 'open', limit: 5 }), 'state: open\nlimit: 5');
    assert.equal(callOutput('mcp__x100__tasks', '{"tasks":[{"title":"A"}]}'), 'tasks: \n  - title: A');
    assert.equal(callOutput('Bash', '{"kept":1}'), '{"kept":1}');
  });

  it('reads edits from every kind of harness', () => {
    const patch = '*** Begin Patch\n*** Update File: a.rs\n@@\n-old\n+new\n*** Add File: b.rs\n+one\n*** End Patch';
    assert.deepEqual(editsOf('apply_patch', { patch }).map(({ path, added, removed }) => [path, added, removed]), [['a.rs', 1, 1], ['b.rs', 1, 0]]);
    assert.deepEqual(editsOf('file_change', [{ path: 'c.rs', kind: 'add', diff: 'x\ny' }]).map(({ path, added }) => [path, added]), [['c.rs', 2]]);
    assert.deepEqual(editsOf('Bash', { command: 'ls' }), []);
  });
});

describe('messages and reports', () => {
  it('names who spoke, and leaves out what agents say to each other', () => {
    const between = { between: { from: 'agt_1', to: 'agt_2' } };
    const blocks = blocksOfThread([said(1, 'builder_to_lead', 'a'), said(2, 'lead_to_builder', 'b'), said(3, 'daemon_to_builder', 'c'), said(4, between, 'd')]);
    assert.deepEqual(blocks.map((block) => block.kind === 'message' && block.text), ['a', 'b', 'c']);
  });

  it('reads a report as finished only when its outcome is completed', () => {
    const report = (outcome: unknown) => blocksOfThread([item(1, { type: 'lead_report', outcome, summary: 'r', task: 'tsk_1' })])[0];
    assert.equal((report('completed') as ReportBlock).completed, true);
    assert.equal((report({ failed: { no_progress: { turns: 3 } } }) as ReportBlock).completed, false);
  });
});
