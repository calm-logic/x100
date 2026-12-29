import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { sendMessage } from '../../src/chat/send';
import type { GatewayClient } from '../../src/gateway/client';
import { GatewayError } from '../../src/gateway/errors';
import { encodeRequest } from '../../src/gateway/jsonRpc';
import type { UploadImagePart } from '../../src/gateway/protocol';
import { bytesIn, fitted, partsOf, sentName } from '../../src/photos/image';
import type { Photo } from '../../src/photos/pick';
import { readPicture } from '../../src/photos/transfer';
import { blocksOfThread } from '../../src/thread/blocks';
import { said, ThreadDaemon } from '../support/threadDaemon';

const GATEWAY_LIMIT = 64 * 1024;

function photo(name: string, bytes: number): Photo {
  const base64 = Buffer.alloc(bytes, name).toString('base64');
  return { id: name, name, base64, uri: `data:image/jpeg;base64,${base64}` };
}

class PhotoDaemon extends ThreadDaemon {
  readonly files: Buffer[] = [];
  readonly sent: string[][] = [];
  dropAtPart = Infinity;
  private held = Buffer.alloc(0);
  private parts = 0;
  waiting = 0;
  mostWaiting = 0;

  constructor() {
    super([]);
  }

  async call(method: string, params: unknown): Promise<unknown> {
    if (method === 'files.upload_image_part') {
      return this.take(params as UploadImagePart);
    }
    if (method === 'chat.send') {
      this.sent.push((params as { attachments: string[] }).attachments);
      return { message: 'msg_1', granted: [] };
    }
    return super.call(method, params);
  }

  private async take(part: UploadImagePart): Promise<unknown> {
    this.waiting++;
    this.mostWaiting = Math.max(this.mostWaiting, this.waiting);
    await new Promise((done) => setImmediate(done));
    this.waiting--;
    if (++this.parts === this.dropAtPart) {
      throw new GatewayError('closed', 'socket closed');
    }
    this.held = part.offset === 0 ? Buffer.alloc(0) : this.held;
    if (this.held.length !== part.offset) {
      throw new GatewayError('rpc', 'out of place', -32002);
    }
    assert.ok(encodeRequest(1_000_000, 'files.upload_image_part', part).length < GATEWAY_LIMIT);
    this.held = Buffer.concat([this.held, Buffer.from(part.data, 'base64')]);
    if (this.held.length < part.size) {
      return { file: null };
    }
    this.files.push(this.held);
    return { file: { id: `fil_${this.files.length}`, name: part.name, media_type: 'image/jpeg', size: part.size } };
  }
}

const send = (client: GatewayClient, photos: Photo[]) => sendMessage(client, 'prj_1', { body: '', photos, inReplyTo: null, target: 'primary', pick: null });

describe('a photo', () => {
  it('is drawn small enough for an agent, keeps its shape, and is never enlarged', () => {
    assert.deepEqual(fitted({ width: 4080, height: 3072 }), { width: 2304, height: 1735 });
    assert.deepEqual(fitted({ width: 1080, height: 2400 }), { width: 1080, height: 2400 });
    const long = fitted({ width: 200, height: 20_000 });
    assert.deepEqual(long, { width: 80, height: 8_000 });
  });

  it('counts its bytes and comes back whole from its parts', () => {
    for (const bytes of [1, 2, 3, 44_999, 45_000, 45_001, 200_000]) {
      const { base64 } = photo('a', bytes);
      assert.equal(bytesIn(base64), bytes);
      const parts = partsOf(base64);
      const whole = parts.map(({ offset, data }) => ({ offset, data: Buffer.from(data, 'base64') }));
      whole.forEach(({ offset }, index) => assert.equal(offset, whole.slice(0, index).reduce((sum, { data }) => sum + data.length, 0)));
      assert.equal(Buffer.concat(whole.map(({ data }) => data)).toString('base64'), base64);
    }
  });

  it('is named as a JPEG with nothing in the name but words', () => {
    assert.equal(sentName('PXL_2026.HEIC', 5), 'PXL_2026.jpg');
    assert.equal(sentName('Фото @/etc\n1.png', 5), 'Фото etc1.jpg');
    assert.equal(sentName(null, 5), 'photo-5.jpg');
  });
});

describe('sending photos', () => {
  it('sends each whole and in order, a few parts at a time, and attaches them to one message', async () => {
    const daemon = new PhotoDaemon();
    const photos = [photo('a', 400_000), photo('b', 10)];
    assert.equal((await send(daemon, photos)).problem, null);
    assert.deepEqual(daemon.files.map((file) => file.toString('base64')), photos.map(({ base64 }) => base64));
    assert.deepEqual(daemon.sent, [['fil_1', 'fil_2']]);
    assert.equal(daemon.mostWaiting, 4);
  });

  it('keeps two messages sent at once from mixing their parts', async () => {
    const daemon = new PhotoDaemon();
    const [first, second] = await Promise.all([send(daemon, [photo('a', 200_000)]), send(daemon, [photo('b', 200_000)])]);
    assert.deepEqual([first.problem, second.problem], [null, null]);
    assert.equal(daemon.files.length, 2);
  });

  it('says a message was not sent when the upload breaks, and sends again only what is missing', async () => {
    const daemon = new PhotoDaemon();
    const photos = [photo('a', 10), photo('b', 200_000)];
    daemon.dropAtPart = 3;
    assert.match((await send(daemon, photos)).problem ?? '', /^Not sent/);
    assert.deepEqual(daemon.sent, []);
    assert.equal((await send(daemon, photos)).problem, null);
    assert.equal(daemon.files.length, 2);
    assert.deepEqual(daemon.sent, [['fil_1', 'fil_2']]);
  });
});

describe('photos in the chat', () => {
  it('are drawn from the message, and one sent from here is not read back', async () => {
    const [block] = blocksOfThread([said(1, 'builder_to_lead', '', { attachments: ['fil_1'] })]);
    assert.ok(block.kind === 'message');
    assert.deepEqual(block.pictures, [{ id: 'fil_1', uri: null }]);
    const daemon = new PhotoDaemon();
    const own = photo('own', 10);
    await send(daemon, [own]);
    assert.equal(await readPicture(daemon, 'prj_1', 'fil_1'), own.uri);
    assert.deepEqual(daemon.calls, []);
  });
});
