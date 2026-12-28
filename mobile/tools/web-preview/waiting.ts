import { GatewayError } from '../../src/gateway/errors';
import { WRONG_STATE_CODE, type DecideAction, type OfProject, type OfTask, type Project, type WaitingItem } from '../../src/gateway/protocol';
import { FIXTURE_PROJECTS } from '../standin-gateway/fixtures';

const [FERNLEAF, HARBOUR] = FIXTURE_PROJECTS;
const SINCE = 1_798_430_000_000;

function item(project: Project, minutes: number, kind: WaitingItem['waiting']['kind'], more: Partial<WaitingItem>): WaitingItem {
  return {
    project: project.project,
    name: project.name,
    waiting: { kind, since: SINCE + minutes * 60_000 },
    label: 'Held action',
    title: '',
    detail: null,
    why: null,
    asks_for_a_path: false,
    cut: false,
    ...more,
  };
}

const FIXTURE: WaitingItem[] = [
  item(FERNLEAF, 1, { held: { action: 'act_1', agent: 'agt_1' } }, {
    title: '[fixture] Tech wants to run a command on build-box (deploying), starting in /srv/fernleaf',
    detail: 'docker compose pull\ndocker compose up -d --remove-orphans --wait --wait-timeout 120',
    why: 'It changes what runs in production.',
  }),
  item(FERNLEAF, 2, { merge: { action: 'act_2', task: 'tsk_2', agent: 'agt_1' } }, {
    label: 'Merge to review',
    title: '[fixture] The work on T-004 (Keep the last line) waits for your review to merge into main, and its check passed',
    detail: '3 files, +48 \u221212\nThe parser keeps the last line.\n\n- `reads_the_last_line` covers it\n- the old format still opens',
  }),
  item(HARBOUR, 3, { held: { action: 'act_3', agent: 'agt_2' } }, {
    title: '[fixture] Site wants to see /srv/photos (a folder) read-only in every sandbox of the project, because "The gallery needs them"',
    asks_for_a_path: true,
  }),
  item(HARBOUR, 4, { question: { message: 'msg_5' } }, {
    label: 'Question',
    title: '[fixture] The project lead asks: Should the old format keep working?',
  }),
  item(HARBOUR, 5, { budget: { spent: 1, limit: 1 } }, {
    label: 'Usage limit reached',
    title: "[fixture] New work waits until you raise the project's usage limit",
  }),
];

export class PreviewWaiting {
  private items: WaitingItem[];

  constructor(private readonly variant: string) {
    this.items = variant === 'empty' ? [] : [...FIXTURE];
  }

  counted(projects: Project[]): Project[] {
    return projects.map((project) => ({ ...project, waiting: this.items.filter((waits) => waits.project === project.project).length }));
  }

  answer(method: string, params: unknown): unknown {
    if (method === 'waiting.list') {
      return { waiting: this.items };
    }
    if (method === 'actions.decide') {
      return this.settle((params as DecideAction).action);
    }
    if (method === 'merges.send_back' || method === 'merges.check_again') {
      return this.settle((params as OfTask).task);
    }
    if (method === 'projects.resume') {
      return this.settle((params as OfProject).project);
    }
    return null;
  }

  private settle(id: string): unknown {
    if (this.variant === 'settled') {
      throw new GatewayError('rpc', 'the action is not held', WRONG_STATE_CODE);
    }
    this.items = this.items.filter(({ waiting }) => !JSON.stringify(waiting.kind).includes(`"${id}"`));
    return {};
  }
}
