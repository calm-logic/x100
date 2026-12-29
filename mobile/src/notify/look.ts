import { callMethod } from '../gateway/methods';
import type { GatewayClient } from '../gateway/client';
import type { Project } from '../gateway/protocol';
import type { LinkSession } from '../link/session';
import { readWaiting, type WaitingEntry } from '../waiting/items';

export const LOOK_TIMEOUT_MS = 25_000;

export type Look = { waiting: WaitingEntry[]; projects: Project[] };
type Session = Pick<LinkSession, 'subscribe' | 'start' | 'stop'>;

export function connected(session: Session, timeoutMs = LOOK_TIMEOUT_MS): Promise<{ client: GatewayClient; projects: Project[] } | null> {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(null), timeoutMs);
    session.subscribe(({ client, projects, unpaired }) => {
      if (unpaired !== null || (client !== null && projects !== null)) {
        clearTimeout(timer);
        resolve(client === null || projects === null ? null : { client, projects });
      }
    });
    session.start();
  });
}

export async function lookOnce(session: Session): Promise<Look | null> {
  try {
    const link = await connected(session);
    if (link === null) {
      return null;
    }
    const { waiting } = await callMethod(link.client, 'waiting.list', {});
    return { waiting: waiting.map(readWaiting), projects: link.projects };
  } finally {
    session.stop();
  }
}
