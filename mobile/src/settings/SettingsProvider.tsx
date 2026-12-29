import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { keep, recall } from '../platform/kept';
import { DEFAULTS, readSettings, type Settings } from './settings';

const KEY = 'settings';

type Held = { settings: Settings; change: (part: Partial<Settings>) => void };

const Current = createContext<Held>({ settings: DEFAULTS, change: () => undefined });

export function SettingsProvider({ children }: { children: ReactNode }) {
  const [settings, setSettings] = useState<Settings | null>(null);

  useEffect(() => {
    void recall(KEY, readSettings).then((kept) => setSettings(kept ?? DEFAULTS));
  }, []);

  const change = useCallback((part: Partial<Settings>) => {
    setSettings((now) => {
      const next = { ...(now ?? DEFAULTS), ...part };
      keep(KEY, next);
      return next;
    });
  }, []);

  const held = useMemo(() => (settings === null ? null : { settings, change }), [settings, change]);
  return held === null ? null : <Current.Provider value={held}>{children}</Current.Provider>;
}

export function useSettings(): Held {
  return useContext(Current);
}
