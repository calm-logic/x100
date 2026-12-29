import { createContext, useContext, useEffect, useMemo, type ReactNode } from 'react';
import { AppState } from 'react-native';
import type { GatewayClient } from '../gateway/client';
import type { Project } from '../gateway/protocol';
import type { DeviceRecord } from '../pairing/store';
import { keepProjects } from './lastKnown';
import type { KnownProjects, LinkSession, LinkSnapshot, UnpairReason } from './session';
import { useLinkSession } from './useLinkSession';

export type Link = {
  snapshot: LinkSnapshot;
  client: GatewayClient | null;
  now: number;
  record: DeviceRecord;
  retry: () => void;
  refresh: () => Promise<void>;
  watchClosely: (on: boolean) => void;
  during: LinkSession['during'];
  unpair: () => void;
};

const Current = createContext<Link | null>(null);

type Props = {
  record: DeviceRecord;
  lastKnown: KnownProjects | null;
  onUnpaired: (reason: UnpairReason) => void;
  onUnpair: () => void;
  children: ReactNode;
};

export function LinkProvider({ record, lastKnown, onUnpaired, onUnpair, children }: Props) {
  const { snapshot, now, session } = useLinkSession(record, lastKnown, onUnpaired);
  const { projects, listedAt, current } = snapshot;

  useEffect(() => {
    if (current && projects !== null && listedAt !== null) {
      keepProjects({ projects, listedAt });
    }
  }, [projects, listedAt, current]);

  useEffect(() => {
    const watching = AppState.addEventListener('change', (state) => {
      if (state === 'active') {
        session.wake();
      }
    });
    return () => watching.remove();
  }, [session]);

  const actions = useMemo(
    () => ({
      retry: () => session.retryNow(),
      refresh: () => session.refreshNow(),
      watchClosely: (on: boolean) => session.watchClosely(on),
      during: <T,>(longCall: Promise<T>) => session.during(longCall),
      unpair: onUnpair,
    }),
    [session, onUnpair],
  );
  const link = useMemo(() => ({ snapshot, client: snapshot.client, now, record, ...actions }), [snapshot, now, record, actions]);
  return <Current.Provider value={link}>{children}</Current.Provider>;
}

export function useLink(): Link {
  const link = useContext(Current);
  if (link === null) {
    throw new Error('useLink outside LinkProvider');
  }
  return link;
}

export function useProject(id: string): Project | null {
  return useLink().snapshot.projects?.find((project) => project.project === id) ?? null;
}
