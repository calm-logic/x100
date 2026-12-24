import assert from 'node:assert/strict';
import { afterEach, beforeEach, describe, it } from 'node:test';
import { connectDaemon, type Daemon } from '../../tools/standin-gateway/daemon';
import { MOCK_PROJECTS, startMockDaemon, type MockDaemon } from '../support/mockDaemon';

describe('the x100d socket client', () => {
  let mock: MockDaemon;
  let daemon: Daemon;

  beforeEach(async () => {
    mock = await startMockDaemon();
    daemon = connectDaemon(mock.socketPath, 2_000);
  });

  afterEach(async () => {
    daemon.close();
    await mock.close();
  });

  const methods = () => mock.requests.map((request) => request.method);
  const helloBuilds = () => mock.requests.filter((request) => request.method === 'hello').map((request) => request.params.build);

  it('adopts the build the daemon reports after -32005, without asking it to restart', async () => {
    assert.deepEqual(await daemon.listProjects(), MOCK_PROJECTS);
    assert.equal((await daemon.welcome()).build, mock.build);
    assert.deepEqual(helloBuilds(), ['live-bridge', mock.build]);
    for (const request of mock.requests.filter((sent) => sent.method === 'hello')) {
      assert.equal(request.params.replace_if_idle, false);
    }
  });

  it('shares one negotiated connection between concurrent calls', async () => {
    await Promise.all([daemon.listProjects(), daemon.listProjects(), daemon.welcome()]);
    assert.deepEqual(methods(), ['hello', 'hello', 'projects.list', 'projects.list']);
  });

  it('reconnects after the socket drops and renegotiates an upgraded daemon', async () => {
    await daemon.listProjects();
    mock.build = 'fedcba654321';
    mock.drop();
    assert.deepEqual(await daemon.listProjects(), MOCK_PROJECTS);
    assert.equal((await daemon.welcome()).build, 'fedcba654321');
  });

  it('retries a list whose connection drops before the answer', async () => {
    await daemon.listProjects();
    mock.dropNextList = true;
    assert.deepEqual(await daemon.listProjects(), MOCK_PROJECTS);
  });

  it('fails on another protocol version and does not loop', async () => {
    mock.protocol = 4;
    await assert.rejects(daemon.listProjects(), /protocol 4/);
    assert.deepEqual(methods(), ['hello']);
  });

  it('fails while the daemon is gone and works once it is back', async () => {
    const missing = connectDaemon(`${mock.socketPath}.missing`, 2_000);
    await assert.rejects(missing.listProjects(), /cannot reach x100d/);
    missing.close();
    assert.deepEqual(await daemon.listProjects(), MOCK_PROJECTS);
  });
});
