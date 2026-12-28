import { useCallback, useEffect, useMemo, useState } from 'react';
import type { GatewayClient } from '../gateway/client';
import type { ThreadAddress, ThreadItem } from '../gateway/protocol';
import { EMPTY_VIEW, ThreadFeed, type ThreadView } from './feed';

export type Thread = ThreadView & { reload: () => void; loadEarlier: () => void };

export function threadId(thread: ThreadAddress): string {
  return typeof thread === 'string' ? thread : [thread.agent, thread.run, thread.call].filter(Boolean).join('/');
}

export function useThread(project: string, thread: ThreadAddress | null, client: GatewayClient | null, seed: ThreadItem[] | null = null): Thread {
  const id = thread === null ? null : threadId(thread);
  const [held, setHeld] = useState<{ id: string | null; view: ThreadView }>({ id: null, view: EMPTY_VIEW });
  const feed = useMemo(
    () => (thread === null ? null : new ThreadFeed(project, thread, (view) => setHeld({ id, view }), seed)),
    [project, id],
  );

  useEffect(() => {
    feed?.follow(client);
    return () => feed?.stop();
  }, [feed, client]);

  const reload = useCallback(() => feed?.follow(client), [feed, client]);
  const loadEarlier = useCallback(() => void feed?.loadEarlier(client), [feed, client]);
  const view = held.id === id ? held.view : { ...EMPTY_VIEW, items: seed };
  return { ...view, reload, loadEarlier };
}
