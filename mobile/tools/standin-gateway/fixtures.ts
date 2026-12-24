import type { Project } from '../../src/gateway/protocol';

export const FIXTURE_PROJECTS: Project[] = [
  {
    agents: 4,
    archived: false,
    dir: '/fixture/fernleaf',
    live: true,
    name: '[fixture] Fernleaf',
    project: 'prj_00000000000000000000000001',
  },
  {
    agents: 0,
    archived: false,
    dir: '/fixture/harbour',
    live: false,
    name: '[fixture] Harbour',
    project: 'prj_00000000000000000000000002',
  },
];

export const FIXTURE_SNAPSHOT = {
  fixture: true,
  daemon: { settings: {} },
  projects: {},
};

export const FIXTURE_EVENT = {
  envelope: {
    at: 0,
    by: 'fixture',
    event: { fixture_notice: { text: '[fixture] stand-in gateway event' } },
    seq: 1,
  },
  log: 'project',
  project: FIXTURE_PROJECTS[0].project,
  subscription: 1,
};
