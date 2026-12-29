import { useState } from 'react';
import { useSettings } from '../settings/SettingsProvider';
import { useToast } from '../ui/Toast';
import { startLooking, stopLooking } from './background';

export function useNotify() {
  const { change } = useSettings();
  const { fail } = useToast();
  const [blocked, setBlocked] = useState(false);

  async function set(on: boolean): Promise<void> {
    try {
      const allowed = on ? await startLooking() : (await stopLooking(), true);
      setBlocked(!allowed);
      change({ notify: on && allowed });
    } catch {
      fail('Could not change notifications.');
    }
  }

  return { blocked, set };
}
