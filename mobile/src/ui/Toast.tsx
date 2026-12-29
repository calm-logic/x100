import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from 'react';
import { StyleSheet } from 'react-native';
import Animated, { FadeInUp, FadeOutUp } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { useHaptics } from './haptics';
import { Text } from './Text';

const SHOWN_MS = 3200;

type Said = { id: number; text: string; failed: boolean };
type Toasts = { say: (text: string) => void; fail: (text: string) => void };

const Current = createContext<Toasts>({ say: () => undefined, fail: () => undefined });

export function useToast(): Toasts {
  return useContext(Current);
}

export function ToastProvider({ children }: { children: ReactNode }) {
  const styles = useStyles();
  const { top } = useSafeAreaInsets();
  const haptics = useHaptics();
  const [said, setSaid] = useState<Said | null>(null);

  const show = useCallback((text: string, failed: boolean) => setSaid((last) => ({ id: (last?.id ?? 0) + 1, text, failed })), []);
  const toasts = useMemo(
    () => ({
      say: (text: string) => {
        haptics.done();
        show(text, false);
      },
      fail: (text: string) => {
        haptics.failed();
        show(text, true);
      },
    }),
    [haptics, show],
  );

  useEffect(() => {
    if (said === null) {
      return;
    }
    const timer = setTimeout(() => setSaid(null), SHOWN_MS);
    return () => clearTimeout(timer);
  }, [said]);

  return (
    <Current.Provider value={toasts}>
      {children}
      {said === null ? null : (
        <Animated.View
          key={said.id}
          entering={FadeInUp.duration(180)}
          exiting={FadeOutUp.duration(160)}
          pointerEvents="none"
          accessibilityLiveRegion="polite"
          style={[styles.toast, { top: top + space.sm }]}
        >
          <Text kind="row" tone={said.failed ? 'error' : 'text'}>
            {said.text}
          </Text>
        </Animated.View>
      )}
    </Current.Provider>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    toast: {
      position: 'absolute',
      alignSelf: 'center',
      maxWidth: '90%',
      paddingHorizontal: space.lg,
      paddingVertical: space.md,
      borderRadius: radius.lg,
      backgroundColor: color.mine,
      elevation: 6,
    },
  }),
);
