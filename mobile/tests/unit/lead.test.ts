import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { addressed, aimAt, type Aim } from '../../src/chat/aim';
import { readDraft } from '../../src/chat/kept';
import { conversationOf, leadBlocks, openQuestions, type LeadChat } from '../../src/chat/lead';
import { pendingBlocks, type Pending } from '../../src/chat/outbox';
import { effortsFor, pickLabel, withModel } from '../../src/chat/picks';
import { sendMessage } from '../../src/chat/send';
import { GatewayError } from '../../src/gateway/errors';
import type { ChatOverview, ThreadItem } from '../../src/gateway/protocol';
import type { Block } from '../../src/thread/blocks';
import { item, said, ThreadDaemon } from '../support/threadDaemon';

const OVERVIEW: ChatOverview = {
  lead: 'agt_1',
  run: 'run_1',
  phase: 'warm',
  pick: null,
  models: [
    { provider: 'claude', provider_label: 'Claude', model: 'claude-opus-5-6', label: 'Claude Opus 5.6', short_label: 'Opus 5.6', efforts: ['low', 'high'] },
    { provider: 'openai', provider_label: 'OpenAI', model: 'gpt-6-codex', label: 'GPT-6 Codex', short_label: 'GPT-6 Codex', efforts: ['low'] },
  ],
  efforts: ['low', 'high', 'max'],
  conversations: [{ target: 'primary', title: 'Main' }],
  messages: [],
  turns: [],
  narration: [],
  held_back: [],
};

const text = (position: number, after: number, words: string) => item(position, { type: 'text', text: words }, { after, item_id: `text_${position}` });
const command = (position: number, after: number, words: string) => item(position, { type: 'command', call: `c${position}`, command: words, output: 'ok' }, { after, item_id: `run_${position}` });
const report = (position: number, more: object = {}) => item(position, { type: 'lead_report', outcome: 'completed', summary: `r${position}`, seq: position, task: 'tsk_1', ...more });

function drawn(part: Partial<LeadChat>): string[] {
  const blocks = leadBlocks({ said: [], worked: [], since: 0, overview: OVERVIEW, target: 'primary', taskConversations: new Map(), ...part });
  return blocks.map(nameOf);
}

function nameOf(block: Block): string {
  if (block.kind === 'work') {
    return block.parts.map((part) => (part.type === 'call' ? part.title : 'thought')).join('+');
  }
  return 'text' in block ? block.text : block.kind;
}

describe('the lead chat with its work', () => {
  it('puts the work a message led to after it, and before the answer', () => {
    const chat = [said(10, 'builder_to_lead', 'ask'), said(20, 'lead_to_builder', 'answer')];
    const worked = [command(1, 10, 'one'), command(2, 12, 'two'), command(3, 25, 'later')];
    assert.deepEqual(drawn({ said: chat, worked }), ['ask', 'one+two', 'answer', 'later']);
  });

  it('draws an answer where it was written, and once', () => {
    const written = { run: 'run_1', items: ['text_2'], at: 1, after: 10 };
    const chat = [said(10, 'builder_to_lead', 'ask'), said(20, 'lead_to_builder', 'answer', { written })];
    const worked = [command(1, 10, 'one'), text(2, 10, 'answer'), command(3, 10, 'more')];
    assert.deepEqual(drawn({ said: chat, worked }), ['ask', 'one', 'answer', 'more']);
  });

  it("hides the lead's own text only while narration is off", () => {
    const worked = [text(1, 5, 'shown'), text(2, 15, 'hidden'), text(3, 25, 'again')];
    assert.deepEqual(drawn({ worked, overview: { ...OVERVIEW, narration: [[10, false], [20, true]] } }), ['shown', 'again']);
  });

  it('leaves out reports still in review, and needs, which the waiting bar shows', () => {
    const chat = [report(10), report(11), item(12, { type: 'need', need: { waiting: {} } })];
    assert.deepEqual(drawn({ said: chat, overview: { ...OVERVIEW, held_back: [11] } }), ['r10']);
  });

  it('shows one conversation at a time: its messages, its work and its reports', () => {
    const chat = [said(10, 'builder_to_lead', 'first'), said(20, 'builder_to_lead', 'second'), report(30, { task: 'tsk_1' }), report(31, { task: 'tsk_2' })];
    const worked = [command(1, 10, 'for first'), command(2, 20, 'for second')];
    const overview: ChatOverview = {
      ...OVERVIEW,
      conversations: [...OVERVIEW.conversations, { target: { thread: 'msg_20' }, title: 'Other' }],
      messages: [['msg_20', 'msg_20']],
      turns: [[20, 'msg_20']],
    };
    const taskConversations = new Map([['tsk_1', null], ['tsk_2', 'msg_20']]);
    const held = { said: chat, worked, overview, taskConversations };
    assert.deepEqual(drawn(held), ['first', 'for first', 'r30']);
    assert.deepEqual(drawn({ ...held, target: { thread: 'msg_20' } }), ['second', 'for second', 'r31']);
  });

  it('starts where the work that is read starts', () => {
    const chat = [said(10, 'builder_to_lead', 'old'), said(20, 'builder_to_lead', 'new')];
    assert.deepEqual(drawn({ said: chat, since: 15 }), ['new']);
  });

  it('keeps an open question that is older than the work that is read', () => {
    const question = { header: 'Colour', options: [] };
    const chat = [said(10, 'lead_to_builder', 'Which?', { question }), said(11, 'builder_to_lead', 'old')];
    assert.deepEqual(drawn({ said: chat, since: 15 }), ['Which?']);
    assert.deepEqual(drawn({ said: [...chat, said(20, 'builder_to_lead', 'Green', { in_reply_to: 'msg_10' })], since: 15 }), ['Green']);
  });

  it('finds the conversation a message is in', () => {
    const overview: ChatOverview = { ...OVERVIEW, messages: [['msg_20', 'msg_18']] };
    assert.deepEqual(conversationOf(overview, 'msg_20'), { thread: 'msg_18' });
    assert.equal(conversationOf(overview, 'msg_1'), 'primary');
  });

  it('counts a question as open until a message answers it', () => {
    const question = { header: 'Colour', options: [{ label: 'Green', description: '', recommended: true }] };
    const asked = said(1, 'lead_to_builder', 'Which?', { question });
    const open = (chat: ThreadItem[]) =>
      openQuestions(leadBlocks({ said: chat, worked: [], since: 0, overview: OVERVIEW, target: 'primary', taskConversations: new Map() })).map((block) => block.question.header);
    assert.deepEqual(open([asked]), ['Colour']);
    assert.deepEqual(open([asked, said(2, 'builder_to_lead', 'Green', { in_reply_to: 'msg_1' })]), []);
  });
});

describe('sending', () => {
  const OUT = { body: 'Green', photos: [], inReplyTo: null, target: 'primary' as const, pick: null };

  it('names the question it answers and not a conversation, and shares no file', async () => {
    const daemon = new ThreadDaemon([]);
    await sendMessage(daemon, 'prj_1', { ...OUT, inReplyTo: 'msg_1' });
    assert.deepEqual(daemon.calls, [{ method: 'chat.send', params: { project: 'prj_1', body: 'Green', attachments: [], in_reply_to: 'msg_1' } }]);
  });

  it('starts a conversation, and sends a model only when one was picked', async () => {
    const daemon = new ThreadDaemon([]);
    await sendMessage(daemon, 'prj_1', { ...OUT, target: 'new', pick: { model: 'gpt-6-codex' } });
    await sendMessage(daemon, 'prj_1', OUT);
    const [first, second] = daemon.calls.map((call) => call.params as Record<string, unknown>);
    assert.deepEqual([first.target, first.pick], ['new', { model: 'gpt-6-codex' }]);
    assert.equal('pick' in second, false);
  });

  it("gives the daemon's reason for a refusal, and does not call an unconfirmed message unsent", async () => {
    const daemon = new ThreadDaemon([]);
    daemon.refuse = new GatewayError('rpc', 'cannot share a path with @', -32003);
    const refused = await sendMessage(daemon, 'prj_1', { ...OUT, body: '@/etc' });
    assert.equal(refused.problem, 'Not sent: cannot share a path with @');
    daemon.refuse = new GatewayError('timeout', 'chat.send timed out');
    const unconfirmed = await sendMessage(daemon, 'prj_1', OUT);
    assert.match(unconfirmed.problem ?? '', /did not confirm/);
  });

  it('shows a message on its way until the chat has it, in its own conversation', () => {
    const sent: Pending = { id: 'p1', text: 'hi', pictures: [], at: 1, target: { thread: 'msg_9' }, message: 'msg_9', inReplyTo: null };
    assert.equal(pendingBlocks([sent], { thread: 'msg_9' }, new Set()).length, 1);
    assert.equal(pendingBlocks([sent], 'primary', new Set()).length, 0);
    assert.equal(pendingBlocks([sent], { thread: 'msg_9' }, new Set(['msg_9'])).length, 0);
  });
});

describe('answering a question', () => {
  const question = { header: 'Colour', options: [{ label: 'Green', description: '', recommended: true }] };
  const asked = said(1, 'lead_to_builder', 'Which?', { question });
  const blocks = (chat: ThreadItem[]) => leadBlocks({ said: chat, worked: [], since: 0, overview: OVERVIEW, target: 'primary', taskConversations: new Map() });
  const aim: Aim = { question: 'msg_1', header: 'Colour', options: true };

  it('marks typed words as the desktop does, and hides the mark', () => {
    assert.deepEqual(aimAt(openQuestions(blocks([asked]))[0]), aim);
    const sent = addressed('Blue, please', aim, new Set());
    assert.deepEqual(sent, { body: 'free-form: Blue, please', inReplyTo: 'msg_1' });
    const answer = said(2, 'builder_to_lead', sent.body, { in_reply_to: 'msg_1' });
    assert.deepEqual(blocks([asked, answer]).map(nameOf), ['Which?', 'Blue, please']);
    assert.deepEqual(blocks([said(3, 'builder_to_lead', 'free-form: is a word')]).map(nameOf), ['free-form: is a word']);
  });

  it('leaves the words alone when the question has no options, and photos alone carry none', () => {
    assert.equal(addressed('Blue', { ...aim, options: false }, new Set()).body, 'Blue');
    assert.deepEqual(addressed('', aim, new Set()), { body: '', inReplyTo: 'msg_1' });
  });

  it('never answers another question once its own was answered elsewhere', () => {
    assert.deepEqual(addressed('Blue', aim, new Set(['msg_1'])), { body: 'Blue', inReplyTo: null });
    assert.deepEqual(addressed('Blue', 'lead', new Set()), { body: 'Blue', inReplyTo: null });
  });

  it('counts a question as answered while its answer is on the way', () => {
    const sent: Pending = { id: 'p1', text: 'free-form: Blue', pictures: [], at: 1, target: 'primary', message: null, inReplyTo: 'msg_1' };
    const drawn = [...blocks([asked]), ...pendingBlocks([sent], 'primary', new Set())];
    assert.deepEqual(openQuestions(drawn), []);
    assert.deepEqual(drawn.map(nameOf), ['Which?', 'Blue']);
  });

  it('keeps what a draft was written for, and takes an older draft as a message to the lead', () => {
    assert.deepEqual(readDraft({ text: 'Blue', aim }), { text: 'Blue', aim });
    assert.deepEqual(readDraft('Blue'), { text: 'Blue', aim: 'lead' });
    assert.deepEqual(readDraft({ text: 'Blue', aim: { question: 1 } }), { text: 'Blue', aim: 'lead' });
    assert.equal(readDraft(null), null);
  });
});

describe('picking a model', () => {
  it('drops an effort that the model does not have', () => {
    const pick = withModel(OVERVIEW, { model: 'claude-opus-5-6', effort: 'high' }, 'gpt-6-codex');
    assert.deepEqual(pick, { model: 'gpt-6-codex' });
    assert.deepEqual(effortsFor(OVERVIEW, pick), ['low']);
  });

  it('makes the whole pick automatic again', () => {
    const pick = withModel(OVERVIEW, { model: 'claude-opus-5-6', fix_subagents: true }, null);
    assert.deepEqual(pick, {});
    assert.equal(pickLabel(OVERVIEW, pick), 'Auto');
  });

  it('names a model that is no longer offered', () => {
    assert.equal(pickLabel(OVERVIEW, { model: 'claude-sonnet-5-6', effort: 'high' }), 'Sonnet 5.6 High');
  });
});
