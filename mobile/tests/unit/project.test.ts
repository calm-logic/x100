import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { drawnFiles, rowsOf } from '../../src/diff/rows';
import { age, span, took } from '../../src/format/clock';
import { modelName, providerOf } from '../../src/format/provider';
import { compact } from '../../src/format/values';
import type { DiffPage, FileBody, Project, RunRow, TaskRow } from '../../src/gateway/protocol';
import { newsSince, readOpens, readSeen, seenNow } from '../../src/notify/news';
import { readRepository, sortedProjects, waitingCount } from '../../src/project/list';
import { filtersOf, latestRunOf, placedTasks, sortedRuns } from '../../src/project/tasks';
import { readSettings } from '../../src/settings/settings';
import type { WaitingEntry } from '../../src/waiting/items';

const project = (id: string, more: Partial<Project> = {}): Project => ({ agents: 0, archived: false, dir: '', live: false, name: id, project: id, ...more });
const last = (at: number, text = 'said', by_builder = false) => ({ last: { at, text, by_builder } });

describe('the project list', () => {
  it('puts what waits first, then the latest', () => {
    const listed = [project('old', last(1)), project('new', last(9)), project('waits', { waiting: 1, ...last(2) }), project('gone', { archived: true })];
    assert.deepEqual(sortedProjects(listed, '', false).map(({ name }) => name), ['waits', 'new', 'old']);
    assert.deepEqual(sortedProjects(listed, '', true).map(({ name }) => name), ['gone']);
    assert.deepEqual(sortedProjects(listed, 'NE said', false).map(({ name }) => name), ['new']);
  });

  it('counts nothing for archived projects', () => {
    assert.equal(waitingCount([project('a', { waiting: 2 }), project('b', { waiting: 3, archived: true })]), 2);
  });
});

describe('a repository for a new project', () => {
  it('reads a name or a pasted address', () => {
    for (const text of [' https://github.com/calm-logic/x100.git ', 'git@github.com:calm-logic/x100.git', 'https://github.com/calm-logic/x100/', 'ssh://git@github.com/calm-logic/x100']) {
      assert.deepEqual(readRepository(text), { provider: 'github', owner: 'calm-logic', repo: 'x100' }, text);
    }
    assert.deepEqual(readRepository('calm-logic/x100'), { provider: null, owner: 'calm-logic', repo: 'x100' });
    assert.deepEqual(readRepository('https://gitlab.com/group/sub/app'), { provider: 'gitlab', owner: 'group/sub', repo: 'app' });
  });

  it('refuses what is not a repository', () => {
    for (const text of ['', 'x100', 'a/b c', '../x', 'a/..', 'https://evil.example/a/b', 'a//b']) {
      assert.equal(readRepository(text), null, text);
    }
  });
});

const task = (number: number, more: Partial<TaskRow> = {}): TaskRow => ({
  task: `tsk_${number}`, number, title: `Task ${number}`, level: 'task', parent: null, status: 'open', state: 'Open', live: false, priority: 'normal',
  conversation: null, assignee: null, assignee_name: null, opened: 0, done: null, note: null, needs_you: 0, comments: 0, ...more,
});
const run = (id: string, more: Partial<RunRow> = {}): RunRow => ({ run: { id, agent: 'agt_1', purpose: 'work', task: 'tsk_1' }, name: id, title: '', phase: 'working', lease: null, opened: 0, active: 0, ended: null, ...more });

describe('tasks and agents', () => {
  it('indents tasks under what they are part of, and not in a filtered list', () => {
    const tasks = [task(1), task(2, { parent: 'tsk_1' }), task(3, { parent: 'tsk_2', status: 'done' })];
    assert.deepEqual(placedTasks(tasks, 'all', '').map(({ depth }) => depth), [0, 1, 2]);
    assert.deepEqual(placedTasks(tasks, 'done', '').map(({ task: row, depth }) => [row.number, depth]), [[3, 0]]);
    assert.deepEqual(placedTasks(tasks, 'all', 't-002').map(({ task: row }) => row.number), [2]);
    assert.deepEqual(filtersOf(tasks).map(({ label, count }) => [label, count]), [['All', 3], ['Open', 2], ['Done', 1]]);
  });

  it('puts working agents first and finished ones last', () => {
    const runs = [run('ended', { phase: 'ended', active: 9 }), run('waits', { phase: 'waiting', active: 5 }), run('works', { active: 1 })];
    assert.deepEqual(sortedRuns(runs).map(({ name }) => name), ['works', 'waits', 'ended']);
    assert.equal(latestRunOf([run('first'), run('second', { opened: 5 })], 'tsk_1')?.name, 'second');
  });
});

describe('a diff', () => {
  const page = (body: FileBody): DiffPage => ({ base: null, page: 0, pages: 1, changed: [{ path: 'a.rs', old_path: null, status: 'modified', added: 1, removed: 0, page: 0 }], files: [{ path: 'a.rs', old_path: null, status: 'modified', body }] });
  const lines = [{ kind: 'context' as const, old: 1, new: 1, text: '\tfn a()' }, { kind: 'added' as const, old: null, new: 2, text: '' }];

  it('gives each line its own pieces, and folds a file to its name', () => {
    const files = drawnFiles(page({ hunks: [{ old_start: 1, new_start: 1, header: '', lines }] }));
    const rows = rowsOf(files, new Set());
    assert.deepEqual(rows.map((row) => row.type), ['file', 'hunk', 'line', 'line']);
    const [, , first, second] = rows;
    assert.ok(first.type === 'line' && second.type === 'line');
    assert.equal(first.pieces.map((piece) => piece.text).join(''), '    fn a()');
    assert.deepEqual(second.pieces, []);
    assert.deepEqual(rowsOf(files, new Set(['a.rs'])).map((row) => row.type), ['file']);
  });

  it('says why a file has no lines', () => {
    const note = (body: FileBody) => rowsOf(drawnFiles(page(body)), new Set()).at(-1);
    for (const body of ['binary', 'credentials', 'nothing', { too_large: { lines: 9 } }, { generated: { lines: 1 } }] as FileBody[]) {
      const row = note(body);
      assert.ok(row?.type === 'note' && row.text !== '', JSON.stringify(body));
    }
  });
});

const waits = (id: string): WaitingEntry => ({ id, action: null, kind: 'held', project: id.split('/')[0], task: null, projectName: 'P', since: 0, label: 'Held action', title: '**Run** it', detail: null, why: null, risk: null, ways: [], note: null });

describe('notifications', () => {
  it('tells only what is new since the app was last open', () => {
    const before = [project('a', last(5)), project('b', last(5))];
    const seen = seenNow([waits('a/held/1')], before);
    assert.deepEqual(newsSince(seen, [waits('a/held/1')], before), []);
    const news = newsSince(seen, [waits('a/held/1'), waits('a/held/2')], [project('a', last(6)), project('b', last(7, '`done`'))]);
    assert.deepEqual(news.map(({ id, title, body }) => [id, title, body]), [['a/held/2', 'P: Held action', 'Run it'], ['reply/b', 'b', 'done']]);
  });

  it("does not repeat the owner's own message, or anything archived", () => {
    const seen = { waiting: [], replies: { a: 1, b: 1 } };
    assert.deepEqual(newsSince(seen, [], [project('a', last(5, 'mine', true)), project('b', { archived: true, ...last(5) })]), []);
  });

  it('reads what was kept and what a tap opens, and refuses anything else', () => {
    assert.deepEqual(readSeen({ waiting: ['a'], replies: { a: 1 } }), { waiting: ['a'], replies: { a: 1 } });
    assert.equal(readSeen({ waiting: 'a' }), null);
    assert.deepEqual(readOpens({ waiting: 'a/held/1' }), { waiting: 'a/held/1' });
    assert.equal(readOpens({ url: 'x' }), null);
  });
});

describe('words', () => {
  it('writes ages, spans, counts and models shortly', () => {
    const now = new Date(2026, 5, 10, 12).getTime();
    assert.deepEqual([10_000, 5 * 60_000, 3 * 3_600_000, 2 * 86_400_000].map((past) => age(now - past, now)), ['now', '5m', '3h', '2d']);
    assert.equal(age(new Date(2025, 0, 3).getTime(), now), '3 Jan 2025');
    assert.deepEqual([4_000, 65_000, 3_900_000].map(span), ['4s', '1m 5s', '1h 5m']);
    assert.deepEqual([40_000, 180_000, 7_200_000].map(took), ['40s', '3m', '2h']);
    assert.deepEqual([950, 1_000, 88_400, 18_420_000].map(compact), ['950', '1k', '88k', '18M']);
    assert.deepEqual(['claude-opus-5-6', 'gpt-6-codex', 'gemini-4-pro', 'claude-haiku-5-5-20261001'].map(modelName), ['Opus 5.6', 'GPT-6 Codex', 'Gemini 4 Pro', 'Haiku 5.5']);
    assert.deepEqual(['claude-opus-5-6', 'gpt-6', 'other'].map(providerOf), ['claude', 'openai', null]);
  });

  it('keeps known settings and drops what it cannot read', () => {
    assert.deepEqual(readSettings({ appearance: 'light', textSize: 'huge', haptics: false }), { appearance: 'light', textSize: 'standard', wrapCode: false, haptics: false, notify: false });
    assert.equal(readSettings('broken').appearance, 'system');
  });
});
