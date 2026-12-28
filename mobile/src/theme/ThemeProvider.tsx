import { createContext, useContext, useMemo, type ReactNode } from 'react';
import { useColorScheme } from 'react-native';
import { useSettings } from '../settings/SettingsProvider';
import { TEXT_SCALE } from '../settings/settings';
import { dark, light, type Palette } from './palette';
import { textStyles, type TextStyles } from './tokens';

export type Theme = { dark: boolean; color: Palette; text: TextStyles };

const Current = createContext<Theme>({ dark: true, color: dark, text: textStyles(1) });

export function ThemeProvider({ children }: { children: ReactNode }) {
  const system = useColorScheme();
  const { settings } = useSettings();
  const isDark = settings.appearance === 'system' ? system !== 'light' : settings.appearance === 'dark';
  const scale = TEXT_SCALE[settings.textSize];
  const theme = useMemo(() => ({ dark: isDark, color: isDark ? dark : light, text: textStyles(scale) }), [isDark, scale]);
  return <Current.Provider value={theme}>{children}</Current.Provider>;
}

export function useTheme(): Theme {
  return useContext(Current);
}

export function themed<T extends object>(make: (theme: Theme) => T): () => T {
  const made = new WeakMap<Theme, T>();
  return function useStyles() {
    const theme = useTheme();
    const known = made.get(theme);
    if (known !== undefined) {
      return known;
    }
    const styles = make(theme);
    made.set(theme, styles);
    return styles;
  };
}
