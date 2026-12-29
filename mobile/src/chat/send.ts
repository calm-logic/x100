import type { GatewayClient } from '../gateway/client';
import { toGatewayError, type GatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import type { ChatPick, ChatTarget } from '../gateway/protocol';

export const MAX_MESSAGE_CHARS = 16_000;

export type Outgoing = { body: string; inReplyTo: string | null; target: ChatTarget; pick: ChatPick | null };
export type Sent = { message: string; failed: null } | { message: null; failed: GatewayError };

export async function sendMessage(client: GatewayClient, project: string, { body, inReplyTo, target, pick }: Outgoing): Promise<Sent> {
  const where = inReplyTo === null ? { target } : {};
  const how = pick === null ? {} : { pick };
  try {
    const { message } = await callMethod(client, 'chat.send', { project, body, attachments: [], in_reply_to: inReplyTo, ...where, ...how });
    return { message, failed: null };
  } catch (error) {
    return { message: null, failed: toGatewayError(error, 'protocol') };
  }
}

export function sendProblem(error: GatewayError): string {
  if (error.kind === 'rpc') {
    return `Not sent: ${error.message}`;
  }
  return 'The desktop did not confirm it. Check the chat before you send again.';
}
