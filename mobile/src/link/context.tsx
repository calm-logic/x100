import { createContext, useContext, type ReactNode } from 'react';
import type { GatewayClient } from '../gateway/client';
import type { Project } from '../gateway/protocol';
import type { Loaded } from '../project/loader';
import type { WaitingEntry } from '../waiting/items';
import type { Computer } from './computers';
import type { LinkSession, LinkSnapshot } from './session';

export type Link = {
  computer: Computer;
  snapshot: LinkSnapshot;
  client: GatewayClient | null;
  waiting: Loaded<WaitingEntry[]>;
  retry: () => void;
  wake: () => Promise<void>;
  refresh: () => Promise<void>;
  watchClosely: (on: boolean) => void;
  during: LinkSession['during'];
};

export type Links = {
  all: Link[];
  several: boolean;
  created: (project: string, computer: string) => void;
  linkOf: (project: string) => Link;
  unpair: () => void;
};

export const EveryLink = createContext<Links | null>(null);
export const CurrentLink = createContext<Link | null>(null);

export function useLinks(): Links {
  const links = useContext(EveryLink);
  if (links === null) {
    throw new Error('useLinks outside LinkProvider');
  }
  return links;
}

export function useLink(): Link {
  const link = useContext(CurrentLink);
  if (link === null) {
    throw new Error('useLink outside LinkProvider');
  }
  return link;
}

export function useProject(id: string): Project | null {
  return useLink().snapshot.projects?.find((project) => project.project === id) ?? null;
}

export function OnLink({ link, children }: { link: Link; children: ReactNode }) {
  return <CurrentLink.Provider value={link}>{children}</CurrentLink.Provider>;
}

export function InProject({ project, children }: { project: string; children: ReactNode }) {
  return <OnLink link={useLinks().linkOf(project)}>{children}</OnLink>;
}
