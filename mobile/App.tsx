import { StatusBar } from 'expo-status-bar';
import { useEffect, useState } from 'react';
import { StyleSheet } from 'react-native';
import { SafeAreaProvider, SafeAreaView } from 'react-native-safe-area-context';
import { forgetPairing } from './src/pairing/forget';
import { restorePairing } from './src/pairing/restore';
import type { DeviceRecord } from './src/pairing/store';
import { unpairedText } from './src/link/messages';
import type { UnpairReason } from './src/link/session';
import { deviceKeys } from './src/platform/deviceKeys';
import { recordStore } from './src/platform/recordStore';
import { PairScreen } from './src/screens/PairScreen';
import { ProjectsScreen } from './src/screens/ProjectsScreen';
import { color } from './src/theme/tokens';

type Session =
  | { status: 'loading' }
  | { status: 'unpaired'; notice: string | null }
  | { status: 'paired'; record: DeviceRecord };

const CLEAR_FAILED = 'Could not clear the old pairing. Pair it again.';

export default function App() {
  const [session, setSession] = useState<Session>({ status: 'loading' });

  useEffect(() => {
    let live = true;
    restorePairing(recordStore, deviceKeys)
      .then((record) => {
        if (live) {
          setSession(record === null ? { status: 'unpaired', notice: null } : { status: 'paired', record });
        }
      })
      .catch(() => {
        if (live) {
          setSession({ status: 'unpaired', notice: null });
        }
      });
    return () => {
      live = false;
    };
  }, []);

  function unpaired(reason: UnpairReason) {
    const notice = unpairedText(reason);
    forgetPairing(recordStore, deviceKeys)
      .then(() => setSession({ status: 'unpaired', notice }))
      .catch(() => setSession({ status: 'unpaired', notice: `${notice} ${CLEAR_FAILED}` }));
  }

  return (
    <SafeAreaProvider>
      <SafeAreaView style={styles.safe}>
        {session.status === 'paired' ? <ProjectsScreen record={session.record} onUnpaired={unpaired} /> : null}
        {session.status === 'unpaired' ? (
          <PairScreen notice={session.notice} onPaired={(record) => setSession({ status: 'paired', record })} />
        ) : null}
        <StatusBar style="dark" />
      </SafeAreaView>
    </SafeAreaProvider>
  );
}

const styles = StyleSheet.create({
  safe: {
    flex: 1,
    backgroundColor: color.bg,
  },
});
