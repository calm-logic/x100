import type { GatewayClient } from '../gateway/client';
import { GatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import type { ImagePartTaken } from '../gateway/protocol';
import { heldPicture, holdPicture } from './held';
import { bytesIn, partsOf } from './image';
import type { Photo } from './pick';

const PARTS_AT_ONCE = 4;
const PART_TIMEOUT_MS = 60_000;
const READ_TIMEOUT_MS = 60_000;

const sentFiles = new WeakMap<Photo, string>();
const reading = new Map<string, Promise<string>>();
let lastUpload: Promise<unknown> = Promise.resolve();

async function sendParts(client: GatewayClient, project: string, { name, base64 }: Photo): Promise<string> {
  const size = bytesIn(base64);
  const answers: Promise<ImagePartTaken>[] = [];
  for (const [index, { offset, data }] of partsOf(base64).entries()) {
    if (index >= PARTS_AT_ONCE) {
      await answers[index - PARTS_AT_ONCE];
    }
    const answer = callMethod(client, 'files.upload_image_part', { project, name, size, offset, data }, PART_TIMEOUT_MS);
    answer.catch(() => undefined);
    answers.push(answer);
  }
  const file = (await Promise.all(answers)).at(-1)?.file ?? null;
  if (file === null) {
    throw new GatewayError('protocol', 'the desktop did not keep the photo');
  }
  return file.id;
}

export async function uploadPhoto(client: GatewayClient, project: string, photo: Photo): Promise<string> {
  const known = sentFiles.get(photo);
  if (known !== undefined) {
    return known;
  }
  const upload = lastUpload.then(() => sendParts(client, project, photo));
  lastUpload = upload.catch(() => undefined);
  const file = await upload;
  sentFiles.set(photo, file);
  holdPicture(file, photo.uri);
  return file;
}

async function read(client: GatewayClient, project: string, id: string): Promise<string> {
  const { file, data } = await callMethod(client, 'files.read', { project, file: id }, READ_TIMEOUT_MS);
  const uri = `data:${file.media_type};base64,${data}`;
  holdPicture(id, uri);
  return uri;
}

export function readPicture(client: GatewayClient, project: string, id: string): Promise<string> {
  const known = heldPicture(id);
  if (known !== null) {
    return Promise.resolve(known);
  }
  const asked = reading.get(id) ?? read(client, project, id).finally(() => reading.delete(id));
  reading.set(id, asked);
  return asked;
}
