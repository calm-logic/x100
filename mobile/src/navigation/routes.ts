import type { NavigatorScreenParams } from '@react-navigation/native';
import { useNavigation } from '@react-navigation/native';
import type { NativeStackNavigationProp, NativeStackScreenProps } from '@react-navigation/native-stack';
import type { ChatTarget, ThreadKey } from '../gateway/protocol';
import type { WaitingAddress } from '../waiting/items';

export type TabRoutes = { Projects: undefined; Waiting: undefined; Settings: undefined };

export type Routes = {
  Tabs: NavigatorScreenParams<TabRoutes> | undefined;
  Chat: { project: string; target?: ChatTarget; message?: string };
  Tasks: { project: string };
  Task: { project: string; task: string };
  Agents: { project: string };
  Thread: { project: string; thread: ThreadKey; title: string };
  Changes: { project: string };
  Commit: { project: string; commit: string };
  Merge: { project: string; task: string };
  Specs: { project: string };
  Spec: { project: string; path: string };
  Usage: { project: string };
  WaitingEntry: WaitingAddress;
  NewProject: undefined;
};

export type ScreenProps<Name extends keyof Routes> = NativeStackScreenProps<Routes, Name>;

export function useGo(): NativeStackNavigationProp<Routes> {
  return useNavigation<NativeStackNavigationProp<Routes>>();
}
