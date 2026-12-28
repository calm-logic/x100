import { useEffect, useState } from 'react';
import { BackHandler } from 'react-native';
import type { Project } from '../gateway/protocol';
import type { UnpairReason } from '../link/session';
import { useLinkSession } from '../link/useLinkSession';
import type { DeviceRecord } from '../pairing/store';
import { ChatScreen } from './ChatScreen';
import { ProjectsScreen } from './ProjectsScreen';

export function PairedScreens({ record, onUnpaired }: { record: DeviceRecord; onUnpaired: (reason: UnpairReason) => void }) {
  const { snapshot, now, session } = useLinkSession(record, onUnpaired);
  const [opened, setOpened] = useState<Project | null>(null);
  const connection = { snapshot, now, onRetry: () => session.retryNow() };

  useEffect(() => {
    session.watchClosely(opened !== null);
    if (opened === null) {
      return;
    }
    const back = BackHandler.addEventListener('hardwareBackPress', () => {
      setOpened(null);
      return true;
    });
    return () => back.remove();
  }, [session, opened]);

  if (opened === null) {
    return <ProjectsScreen {...connection} daemonName={record.daemonName} onOpen={setOpened} />;
  }
  const project = snapshot.projects?.find((listed) => listed.project === opened.project) ?? opened;
  return <ChatScreen key={project.project} {...connection} project={project} onBack={() => setOpened(null)} />;
}
