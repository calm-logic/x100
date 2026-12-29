import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { AppState } from 'react-native';
import { callMethod } from '../gateway/methods';
import type { DeviceRecord } from '../pairing/store';
import { readWaiting } from '../waiting/items';
import { useLoadedFrom } from '../project/useLoaded';
import { computersOf, linkedFrom, sameLinked, type Computer, type Linked } from './computers';
import { CurrentLink, EveryLink, type Link, type Links } from './context';
import { keepLinked, keepProjects, type Known } from './lastKnown';
import type { UnpairReason } from './session';
import { useLinkSession } from './useLinkSession';

const LOOK_FOR_COMPUTERS_MS = 20_000;

type ConnectionProps = {
  computer: Computer;
  known: Known;
  onLink: (id: string, link: Link | null) => void;
  onUnpaired: (reason: UnpairReason) => void;
};

function Connection({ computer, known, onLink, onUnpaired }: ConnectionProps) {
  const { id } = computer;
  const { snapshot, session } = useLinkSession(computer, known.projects[id] ?? null, onUnpaired);
  const { projects, listedAt, current, client } = snapshot;
  const waiting = useLoadedFrom({ client, snapshot }, `waiting/${id}`, async (live) => (await callMethod(live, 'waiting.list', {})).waiting.map(readWaiting), { live: true });

  useEffect(() => {
    if (current && projects !== null && listedAt !== null) {
      keepProjects(id, { projects, listedAt });
    }
  }, [id, projects, listedAt, current]);

  useEffect(() => {
    const watching = AppState.addEventListener('change', (state) => {
      if (state === 'active') {
        void session.wake();
      }
    });
    return () => watching.remove();
  }, [session]);

  const actions = useMemo(
    () => ({
      retry: () => session.retryNow(),
      wake: () => session.wake(),
      refresh: () => session.refreshNow(),
      watchClosely: (on: boolean) => session.watchClosely(on),
      during: <T,>(longCall: Promise<T>) => session.during(longCall),
    }),
    [session],
  );
  const { value, problem, refreshing, reload, refresh } = waiting;
  const link = useMemo(
    () => ({ computer, snapshot, client, waiting: { value, problem, refreshing, reload, refresh }, ...actions }),
    [computer, snapshot, client, value, problem, refreshing, reload, refresh, actions],
  );
  useLayoutEffect(() => onLink(id, link), [id, link, onLink]);
  useLayoutEffect(() => () => onLink(id, null), [id, onLink]);
  return null;
}

type Props = {
  record: DeviceRecord;
  known: Known;
  onUnpaired: (reason: UnpairReason) => void;
  onUnpair: () => void;
  children: ReactNode;
};

export function LinkProvider({ record, known, onUnpaired, onUnpair, children }: Props) {
  const [linked, setLinked] = useState<Linked[]>(known.linked);
  const [links, setLinks] = useState<Record<string, Link>>({});
  const owners = useRef(new Map<string, string>());
  const computers = useMemo(() => computersOf(record, linked), [record, linked]);

  const onLink = useCallback((id: string, link: Link | null) => {
    setLinks(({ [id]: _, ...others }) => (link === null ? others : { ...others, [id]: link }));
  }, []);

  const paired = links[record.fingerprint256];
  const client = paired?.client ?? null;
  useEffect(() => {
    if (client === null) {
      return;
    }
    const look = () => {
      callMethod(client, 'computers.list', {})
        .then((list) => {
          const found = linkedFrom(list.computers);
          keepLinked(found);
          setLinked((held) => (sameLinked(held, found) ? held : found));
        })
        .catch(() => undefined);
    };
    look();
    const timer = setInterval(look, LOOK_FOR_COMPUTERS_MS);
    return () => clearInterval(timer);
  }, [client]);

  const created = useCallback((project: string, computer: string) => {
    owners.current.set(project, computer);
  }, []);
  const every = useMemo<Links | null>(() => {
    const all = computers.flatMap(({ id }) => links[id] ?? []);
    if (paired === undefined) {
      return null;
    }
    const linkOf = (project: string) =>
      all.find(({ snapshot }) => snapshot.projects?.some((listed) => listed.project === project)) ?? links[owners.current.get(project) ?? ''] ?? paired;
    return { all, several: computers.length > 1, created, linkOf, unpair: onUnpair };
  }, [computers, links, paired, created, onUnpair]);

  return (
    <>
      {computers.map((computer) => (
        <Connection key={`${computer.id} ${computer.record.gateway}`} computer={computer} known={known} onLink={onLink} onUnpaired={onUnpaired} />
      ))}
      {every === null || paired === undefined ? null : (
        <EveryLink.Provider value={every}>
          <CurrentLink.Provider value={paired}>{children}</CurrentLink.Provider>
        </EveryLink.Provider>
      )}
    </>
  );
}
