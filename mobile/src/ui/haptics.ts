import * as Haptics from 'expo-haptics';
import { useMemo } from 'react';
import { useSettings } from '../settings/SettingsProvider';

const ignore = () => undefined;

export function useHaptics() {
  const { haptics } = useSettings().settings;
  return useMemo(() => {
    const when = (run: () => Promise<void>) => () => {
      if (haptics) {
        run().catch(ignore);
      }
    };
    return {
      tap: when(() => Haptics.selectionAsync()),
      done: when(() => Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success)),
      failed: when(() => Haptics.notificationAsync(Haptics.NotificationFeedbackType.Error)),
      hold: when(() => Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium)),
    };
  }, [haptics]);
}
