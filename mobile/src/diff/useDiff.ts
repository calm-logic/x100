import { useCallback, useEffect, useRef, useState } from 'react';
import type { GatewayClient } from '../gateway/client';
import { toGatewayError } from '../gateway/errors';
import type { DiffPage } from '../gateway/protocol';
import { useLink } from '../link/LinkProvider';
import { drawnFiles, type Drawn } from './rows';

export type Diff<P> = { first: P | null; files: Drawn[]; more: boolean; problem: string | null; loadMore: () => void; reload: () => void };

type Held<P> = { pages: P[]; files: Drawn[] };

const NOT_LOADED = 'The changes did not load.';

export function useDiff<P extends DiffPage>(key: string, read: (client: GatewayClient, page: number) => Promise<P>): Diff<P> {
  const { client } = useLink();
  const [held, setHeld] = useState<Held<P>>({ pages: [], files: [] });
  const [problem, setProblem] = useState<string | null>(null);
  const reading = useRef(false);
  const latest = useRef(read);
  latest.current = read;

  const load = useCallback(
    async (page: number) => {
      if (client === null || reading.current) {
        return;
      }
      reading.current = true;
      setProblem(null);
      try {
        const answer = await latest.current(client, page);
        const drawn = drawnFiles(answer);
        setHeld((now) => (page === 0 ? { pages: [answer], files: drawn } : { pages: [...now.pages, answer], files: [...now.files, ...drawn] }));
      } catch (error) {
        const { kind, message } = toGatewayError(error, 'protocol');
        setProblem(kind === 'rpc' ? message : NOT_LOADED);
      } finally {
        reading.current = false;
      }
    },
    [client],
  );

  const empty = held.pages.length === 0;
  useEffect(() => {
    if (empty) {
      void load(0);
    }
  }, [load, key, empty]);

  const [first = null] = held.pages;
  const next = held.pages.length;
  const more = first !== null && next < first.pages;
  return { first, files: held.files, more, problem, loadMore: () => void (more && load(next)), reload: () => void load(next) };
}
