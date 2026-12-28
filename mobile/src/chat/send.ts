import type { GatewayClient } from '../gateway/client';
import { toGatewayError, type GatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';

export const MAX_MESSAGE_CHARS = 16_000;

export async function sendMessage(
  client: GatewayClient,
  project: string,
  body: string,
  inReplyTo: string | null,
): Promise<GatewayError | null> {
  try {
    await callMethod(client, 'chat.send', { project, body, attachments: [], in_reply_to: inReplyTo });
    return null;
  } catch (error) {
    return toGatewayError(error, 'protocol');
  }
}

export function sendProblem(error: GatewayError): string {
  if (error.kind === 'rpc') {
    return `Not sent: ${error.message}`;
  }
  return 'The desktop did not confirm it. Check the chat before you send again.';
}
