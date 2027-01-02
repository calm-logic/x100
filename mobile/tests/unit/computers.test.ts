import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import type { Project } from '../../src/gateway/protocol';
import { computersOf, linkedFrom, readLinked } from '../../src/link/computers';
import { everyProject, everyWaiting } from '../../src/link/merged';
import { INITIAL_SNAPSHOT, type LinkPhase } from '../../src/link/session';
import { projectOf } from '../../src/navigation/projectOf';
import type { DeviceRecord } from '../../src/pairing/store';
import { sortedProjects } from '../../src/project/list';
import type { WaitingEntry } from '../../src/waiting/items';

const print = (byte: string) => Array.from({ length: 32 }, () => byte).join(':');
const RECORD: DeviceRecord = {
  gateway: 'wss://pc.example:8443',
  fingerprint256: print('AA'),
  daemonName: 'pc',
  phoneName: 'Pixel',
  keyAlias: 'key',
  keyBacking: 'hardware',
  publicKey: 'AAAA',
  pairedAt: 1,
};
const MAC = { name: 'mac', gateway: 'wss://mac.example:8443', fingerprint256: print('BB') };

describe('the computers a phone reaches', () => {
  it('are the one it paired with and the ones linked to it, with the same key', () => {
    const [pc, mac] = computersOf(RECORD, [MAC]);
    assert.deepEqual([pc.name, pc.paired, pc.record], ['pc', true, RECORD]);
    assert.deepEqual([mac.name, mac.paired], ['mac', false]);
    assert.deepEqual(mac.record, { ...RECORD, gateway: MAC.gateway, fingerprint256: MAC.fingerprint256, daemonName: 'mac' });
  });

  it('leave out the paired computer itself, a repeat, and an address that is not one', () => {
    const itself = { ...MAC, fingerprint256: RECORD.fingerprint256 };
    const nowhere = { ...MAC, gateway: 'http://mac', fingerprint256: print('CC') };
    assert.deepEqual(
      computersOf(RECORD, [itself, MAC, MAC, nowhere]).map(({ name }) => name),
      ['pc', 'mac'],
    );
  });

  it('are read from what the desktop lists and from what was kept', () => {
    const listed = { computer: 'cmp_1', name: 'mac', gateway: MAC.gateway, fingerprint: MAC.fingerprint256, reachable: false };
    assert.deepEqual(linkedFrom([listed]), [MAC]);
    assert.deepEqual(readLinked([MAC, { name: 'x' }, null]), [MAC]);
    assert.equal(readLinked('no'), null);
  });
});

const project = (id: string, more: Partial<Project> = {}): Project => ({ agents: 0, archived: false, dir: '', live: false, name: id, project: id, ...more });
const entry = (id: string, since: number) => ({ id, since }) as WaitingEntry;

function link(name: string, phase: LinkPhase, projects: Project[] | null, waits: WaitingEntry[] | null = null) {
  return { computer: { name }, snapshot: { ...INITIAL_SNAPSHOT, phase, projects }, waiting: { value: waits } };
}

describe('the lists of every computer', () => {
  it('name the computer only when there is more than one', () => {
    assert.deepEqual(everyProject([link('pc', 'retrying', [project('a')])]), [{ ...project('a'), computer: null, away: false }]);
    const listed = everyProject([link('pc', 'connected', [project('a')]), link('mac', 'retrying', [project('b')])]) ?? [];
    assert.deepEqual(
      listed.map(({ name, computer, away }) => [name, computer, away]),
      [
        ['a', 'pc', false],
        ['b', 'mac', true],
      ],
    );
    assert.deepEqual(
      sortedProjects(listed, 'MAC', false).map(({ name }) => name),
      ['b'],
    );
  });

  it('are unknown until one computer has answered', () => {
    assert.equal(everyProject([link('pc', 'connecting', null), link('mac', 'connecting', null)]), null);
    assert.equal(everyProject([link('pc', 'connecting', null), link('mac', 'connected', [])])?.length, 0);
  });

  it('mark what comes from a computer that is not connected, also while it is tried again', () => {
    const away = (phase: LinkPhase, attempt: number) => {
      const mac = link('mac', phase, [], [entry('b', 2)]);
      const waiting = everyWaiting([link('pc', 'connected', [], [entry('a', 1)]), { ...mac, snapshot: { ...mac.snapshot, attempt } }]);
      return waiting?.map((placed) => placed.away);
    };
    assert.deepEqual(away('retrying', 2), [false, true]);
    assert.deepEqual(away('connecting', 2), [false, true]);
    assert.deepEqual(away('failed', 1), [false, true]);
    assert.deepEqual(away('connecting', 1), [false, false]);
    assert.deepEqual(away('connected', 0), [false, false]);
  });

  it('put what waits longest first, whichever computer it is on', () => {
    const waiting = everyWaiting([link('pc', 'connected', [], [entry('a', 1), entry('c', 3)]), link('mac', 'connected', [], [entry('b', 2)])]);
    assert.deepEqual(
      waiting?.map(({ id, computer }) => [id, computer]),
      [
        ['a', 'pc'],
        ['b', 'mac'],
        ['c', 'pc'],
      ],
    );
  });
});

describe('the project a screen is about', () => {
  it('comes from its project or from the id of a waiting item', () => {
    assert.equal(projectOf({ project: 'prj_1', task: 'tsk_1' }), 'prj_1');
    assert.equal(projectOf({ id: 'prj_2/held/act_1' }), 'prj_2');
    assert.equal(projectOf({ project: 'prj_3', action: 'act_1' }), 'prj_3');
    assert.equal(projectOf(undefined), null);
  });
});
