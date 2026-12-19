import { StatusBar } from 'expo-status-bar';
import { useEffect, useState } from 'react';
import { SafeAreaView, StyleSheet } from 'react-native';
import { restorePairing } from './src/pairing/restore';
import type { DeviceRecord } from './src/pairing/store';
import { deviceKeys } from './src/platform/deviceKeys';
import { recordStore } from './src/platform/recordStore';
import { PairScreen } from './src/screens/PairScreen';
import { ProjectsScreen } from './src/screens/ProjectsScreen';
import { color } from './src/theme/tokens';

type Session = { status: 'loading' } | { status: 'unpaired' } | { status: 'paired'; record: DeviceRecord };

export default function App() {
  const [session, setSession] = useState<Session>({ status: 'loading' });

  useEffect(() => {
    let live = true;
    restorePairing(recordStore, deviceKeys)
      .then((record) => {
        if (live) {
          setSession(record === null ? { status: 'unpaired' } : { status: 'paired', record });
        }
      })
      .catch(() => {
        if (live) {
          setSession({ status: 'unpaired' });
        }
      });
    return () => {
      live = false;
    };
  }, []);

  return (
    <SafeAreaView style={styles.safe}>
      {session.status === 'paired' ? <ProjectsScreen daemonName={session.record.daemonName} /> : null}
      {session.status === 'unpaired' ? <PairScreen onPaired={(record) => setSession({ status: 'paired', record })} /> : null}
      <StatusBar style="dark" />
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  safe: {
    flex: 1,
    backgroundColor: color.bg,
  },
});
