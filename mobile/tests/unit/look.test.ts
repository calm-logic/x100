import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { GatewayError } from '../../src/gateway/errors';
import { INITIAL_SNAPSHOT, type LinkSnapshot } from '../../src/link/session';
import { connected, lookOnce } from '../../src/notify/look';
import { ThreadDaemon } from '../support/threadDaemon';

function sessionOf(then: Partial<LinkSnapshot>[]) {
  let tell: (snapshot: LinkSnapshot) => void = () => undefined;
  const session = {
    stops: 0,
    subscribe: (listener: (snapshot: LinkSnapshot) => void) => {
      tell = listener;
      return () => undefined;
    },
    start: () => then.forEach((next) => tell({ ...INITIAL_SNAPSHOT, ...next })),
    stop: () => void session.stops++,
  };
  return session;
}

describe('the check while the app is closed', () => {
  it('closes its connection when the daemon refuses the phone, and when a read fails', async () => {
    const refused = sessionOf([{ unpaired: 'refused' }]);
    assert.equal(await lookOnce(refused), null);
    assert.equal(refused.stops, 1);

    const client = new ThreadDaemon([]);
    client.refuse = new GatewayError('closed', 'gone');
    const failing = sessionOf([{ client, projects: [] }]);
    await assert.rejects(lookOnce(failing));
    assert.equal(failing.stops, 1);
  });

  it('gives up when no connection comes', async () => {
    assert.equal(await connected(sessionOf([{ phase: 'retrying' }]), 5), null);
  });
});
