import * as Notifications from 'expo-notifications';
import { useEffect } from 'react';
import { useGo } from '../navigation/routes';
import { readOpens } from './news';

export function Tapped() {
  const go = useGo();
  const response = Notifications.useLastNotificationResponse();
  useEffect(() => {
    const opens = readOpens(response?.notification.request.content.data);
    if (opens === null) {
      return;
    }
    Notifications.clearLastNotificationResponse();
    if ('waiting' in opens) {
      go.navigate('WaitingEntry', { id: opens.waiting });
      return;
    }
    go.navigate('Chat', { project: opens.project });
  }, [response, go]);
  return null;
}
