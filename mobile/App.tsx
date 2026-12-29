import { useFonts } from 'expo-font';
import * as SplashScreen from 'expo-splash-screen';
import { StatusBar } from 'expo-status-bar';
import * as SystemUI from 'expo-system-ui';
import { useCallback, useEffect, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { GestureHandlerRootView } from 'react-native-gesture-handler';
import { KeyboardProvider } from 'react-native-keyboard-controller';
import { SafeAreaProvider } from 'react-native-safe-area-context';
import { forgetKnown, recallProjects } from './src/link/lastKnown';
import { LinkProvider } from './src/link/LinkProvider';
import { unpairedText } from './src/link/messages';
import type { KnownProjects, UnpairReason } from './src/link/session';
import { Navigator } from './src/navigation/Navigator';
import { stopLooking } from './src/notify/background';
import { forgetPairing } from './src/pairing/forget';
import { restorePairing } from './src/pairing/restore';
import type { DeviceRecord } from './src/pairing/store';
import { deviceKeys } from './src/platform/deviceKeys';
import { recordStore } from './src/platform/recordStore';
import { forgetLoaded } from './src/project/loader';
import { PairScreen } from './src/screens/PairScreen';
import { SettingsProvider, useSettings } from './src/settings/SettingsProvider';
import { ThemeProvider, useTheme } from './src/theme/ThemeProvider';
import { font } from './src/theme/tokens';
import { ToastProvider } from './src/ui/Toast';

type Session =
  | { status: 'loading' }
  | { status: 'leaving'; notice: string | null }
  | { status: 'unpaired'; notice: string | null }
  | { status: 'paired'; record: DeviceRecord; lastKnown: KnownProjects | null };

const CLEAR_FAILED = 'Could not clear the old pairing. Pair it again.';

void SplashScreen.preventAutoHideAsync();

async function restored(): Promise<Session> {
  const record = await restorePairing(recordStore, deviceKeys);
  return record === null ? { status: 'unpaired', notice: null } : { status: 'paired', record, lastKnown: await recallProjects() };
}

async function forget(): Promise<void> {
  forgetLoaded();
  await stopLooking().catch(() => undefined);
  await forgetKnown().catch(() => undefined);
  await forgetPairing(recordStore, deviceKeys);
}

function Paired() {
  const { dark, color } = useTheme();
  const { change } = useSettings();
  const [session, setSession] = useState<Session>({ status: 'loading' });

  useEffect(() => {
    let live = true;
    restored()
      .catch((): Session => ({ status: 'unpaired', notice: null }))
      .then((found) => {
        if (live) {
          setSession(found);
        }
        void SplashScreen.hideAsync();
      });
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    void SystemUI.setBackgroundColorAsync(color.bg);
  }, [color.bg]);

  const leave = useCallback(
    (notice: string | null) => {
      change({ notify: false });
      setSession({ status: 'leaving', notice });
    },
    [change],
  );
  useEffect(() => {
    if (session.status !== 'leaving') {
      return;
    }
    const { notice } = session;
    forget()
      .then(() => setSession({ status: 'unpaired', notice }))
      .catch(() => setSession({ status: 'unpaired', notice: [notice, CLEAR_FAILED].filter(Boolean).join(' ') }));
  }, [session]);
  const unpaired = useCallback((reason: UnpairReason) => leave(unpairedText(reason)), [leave]);
  const unpair = useCallback(() => leave(null), [leave]);

  return (
    <View style={[styles.fill, { backgroundColor: color.bg }]}>
      <StatusBar style={dark ? 'light' : 'dark'} />
      {session.status === 'paired' ? (
        <LinkProvider key={session.record.publicKey} record={session.record} lastKnown={session.lastKnown} onUnpaired={unpaired} onUnpair={unpair}>
          <Navigator />
        </LinkProvider>
      ) : null}
      {session.status === 'unpaired' ? (
        <PairScreen notice={session.notice} onPaired={(record) => setSession({ status: 'paired', record, lastKnown: null })} />
      ) : null}
    </View>
  );
}

export default function App() {
  const [loaded, failed] = useFonts({
    [font.regular]: require('./assets/fonts/Geist-Regular.ttf'),
    [font.medium]: require('./assets/fonts/Geist-Medium.ttf'),
    [font.strong]: require('./assets/fonts/Geist-SemiBold.ttf'),
    [font.mono]: require('./assets/fonts/GeistMono-Regular.ttf'),
  });
  if (!loaded && failed === null) {
    return null;
  }
  return (
    <GestureHandlerRootView style={styles.fill}>
      <SafeAreaProvider>
        <KeyboardProvider>
          <SettingsProvider>
            <ThemeProvider>
              <ToastProvider>
                <Paired />
              </ToastProvider>
            </ThemeProvider>
          </SettingsProvider>
        </KeyboardProvider>
      </SafeAreaProvider>
    </GestureHandlerRootView>
  );
}

const styles = StyleSheet.create({ fill: { flex: 1 } });
