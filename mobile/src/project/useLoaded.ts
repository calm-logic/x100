import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useLink } from '../link/context';
import type { GatewayClient } from '../gateway/client';
import type { LinkSnapshot } from '../link/session';
import { heldValue, Loader, type Loaded, type LoadState, type Read } from './loader';

type From = { client: GatewayClient | null; snapshot: LinkSnapshot };

export function useLoaded<T>(key: string, read: Read<T>, options: { live?: boolean } = {}): Loaded<T> {
  return useLoadedFrom(useLink(), key, read, options);
}

export function useLoadedFrom<T>({ client, snapshot }: From, key: string, read: Read<T>, { live = false }: { live?: boolean } = {}): Loaded<T> {
  const [shown, setShown] = useState<LoadState<T> & { key: string }>({ key, value: null, problem: null });
  const [refreshing, setRefreshing] = useState(false);
  const latest = useRef(read);
  latest.current = read;
  const loader = useMemo(() => new Loader<T>(key, (state) => setShown({ key, ...state })), [key]);

  const refresh = useCallback(() => loader.load(client, (live) => latest.current(live)), [loader, client]);
  const reload = useCallback(() => {
    setRefreshing(true);
    void refresh().finally(() => setRefreshing(false));
  }, [refresh]);

  const beat = live ? snapshot.listedAt : null;
  useEffect(() => {
    void refresh();
  }, [refresh, beat]);
  useEffect(() => () => loader.drop(), [loader]);

  const state = shown.key === key && (shown.value !== null || shown.problem !== null) ? shown : { value: heldValue<T>(key), problem: null };
  return { value: state.value, problem: state.problem, refreshing, reload, refresh };
}
