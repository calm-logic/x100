import * as BackgroundTask from 'expo-background-task';
import * as Notifications from 'expo-notifications';
import * as TaskManager from 'expo-task-manager';
import { AppState } from 'react-native';
import { computersOf, type Computer } from '../link/computers';
import { recallLinked } from '../link/lastKnown';
import { sessionFor } from '../link/useLinkSession';
import { restorePairing } from '../pairing/restore';
import { deviceKeys } from '../platform/deviceKeys';
import { recordStore } from '../platform/recordStore';
import { lookOnce } from './look';
import { newsSince, seenNow, type Notice } from './news';
import { keepSeen, recallSeen } from './seen';

const TASK = 'x100-look';
const CHANNEL = 'x100';
const EVERY_MINUTES = 15;

async function show({ id, title, body, opens }: Notice): Promise<void> {
  await Notifications.scheduleNotificationAsync({ identifier: id, content: { title, body, data: opens }, trigger: { channelId: CHANNEL } });
}

async function look(): Promise<void> {
  const record = await restorePairing(recordStore, deviceKeys);
  if (record === null || AppState.currentState === 'active') {
    return;
  }
  await Promise.all(computersOf(record, await recallLinked()).map(lookAt));
}

async function lookAt(computer: Computer): Promise<void> {
  const found = await lookOnce(sessionFor(computer, null)).catch(() => null);
  if (found === null) {
    return;
  }
  const seen = await recallSeen(computer.id);
  keepSeen(computer.id, seenNow(found.waiting, found.projects));
  if (seen !== null) {
    await Promise.all(newsSince(seen, found.waiting, found.projects).map(show));
  }
}

export function defineLook(): void {
  TaskManager.defineTask(TASK, async () => {
    try {
      await look();
      return BackgroundTask.BackgroundTaskResult.Success;
    } catch {
      return BackgroundTask.BackgroundTaskResult.Failed;
    }
  });
}

export async function startLooking(): Promise<boolean> {
  await Notifications.setNotificationChannelAsync(CHANNEL, { name: 'Replies and waiting items', importance: Notifications.AndroidImportance.HIGH });
  const { granted } = await Notifications.requestPermissionsAsync();
  if (granted) {
    await BackgroundTask.registerTaskAsync(TASK, { minimumInterval: EVERY_MINUTES });
  }
  return granted;
}

export async function stopLooking(): Promise<void> {
  if (await TaskManager.isTaskRegisteredAsync(TASK)) {
    await BackgroundTask.unregisterTaskAsync(TASK);
  }
  await Notifications.dismissAllNotificationsAsync();
}

