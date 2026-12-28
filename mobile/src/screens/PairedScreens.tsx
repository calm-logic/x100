import { useCallback, useEffect, useState } from 'react';
import type { Project } from '../gateway/protocol';
import type { UnpairReason } from '../link/session';
import { useLinkSession } from '../link/useLinkSession';
import type { DeviceRecord } from '../pairing/store';
import { ChatScreen } from './ChatScreen';
import { ProjectsScreen } from './ProjectsScreen';
import { useBackButton } from './useBackButton';
import { WaitingScreen } from './WaitingScreen';

type Place = { at: 'waiting' } | { at: 'chat'; project: Project };

export function PairedScreens({ record, onUnpaired }: { record: DeviceRecord; onUnpaired: (reason: UnpairReason) => void }) {
  const { snapshot, now, session } = useLinkSession(record, onUnpaired);
  const [trail, setTrail] = useState<Place[]>([]);
  const connection = { snapshot, now, onRetry: () => session.retryNow() };
  const place = trail.at(-1);
  const away = place !== undefined;
  const open = (next: Place) => setTrail((places) => [...places, next]);
  const back = useCallback(() => setTrail((places) => places.slice(0, -1)), []);

  useEffect(() => session.watchClosely(away), [session, away]);
  useBackButton(away ? back : null);

  if (place === undefined) {
    return (
      <ProjectsScreen
        {...connection}
        daemonName={record.daemonName}
        onOpen={(project) => open({ at: 'chat', project })}
        onOpenWaiting={() => open({ at: 'waiting' })}
      />
    );
  }
  if (place.at === 'waiting') {
    return <WaitingScreen {...connection} onBack={back} onOpenChat={(project) => open({ at: 'chat', project })} />;
  }
  const project = snapshot.projects?.find((listed) => listed.project === place.project.project) ?? place.project;
  return <ChatScreen key={project.project} {...connection} project={project} onBack={back} />;
}
