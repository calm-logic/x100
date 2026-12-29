import type { GatewayClient } from '../gateway/client';
import { toGatewayError, type GatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import type { ChatPick, ChatTarget } from '../gateway/protocol';
import type { Photo } from '../photos/pick';
import { uploadPhoto } from '../photos/transfer';

export const MAX_MESSAGE_CHARS = 16_000;

export type Outgoing = { body: string; photos: Photo[]; inReplyTo: string | null; target: ChatTarget; pick: ChatPick | null };
export type Sent = { message: string; problem: null } | { message: null; problem: string };

function refusal({ message }: GatewayError): string {
  return `Not sent: ${message}`;
}

async function upload(client: GatewayClient, project: string, photos: Photo[]): Promise<string[]> {
  const files: string[] = [];
  for (const photo of photos) {
    files.push(await uploadPhoto(client, project, photo));
  }
  return files;
}

export async function sendMessage(client: GatewayClient, project: string, { body, photos, inReplyTo, target, pick }: Outgoing): Promise<Sent> {
  let attachments: string[];
  try {
    attachments = await upload(client, project, photos);
  } catch (error) {
    const failed = toGatewayError(error, 'protocol');
    return { message: null, problem: failed.kind === 'rpc' ? refusal(failed) : 'Not sent: the connection was lost during the upload.' };
  }
  const where = inReplyTo === null ? { target } : {};
  const how = pick === null ? {} : { pick };
  try {
    const { message } = await callMethod(client, 'chat.send', { project, body, attachments, in_reply_to: inReplyTo, ...where, ...how });
    return { message, problem: null };
  } catch (error) {
    const failed = toGatewayError(error, 'protocol');
    return { message: null, problem: failed.kind === 'rpc' ? refusal(failed) : 'The desktop did not confirm it. Check the chat before you send again.' };
  }
}
