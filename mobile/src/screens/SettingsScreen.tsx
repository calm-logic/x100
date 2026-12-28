import Constants from 'expo-constants';
import { useState } from 'react';
import { ScrollView, StyleSheet, View } from 'react-native';
import { useLink } from '../link/LinkProvider';
import { useNotify } from '../notify/useNotify';
import { useSettings } from '../settings/SettingsProvider';
import type { Appearance, TextSize } from '../settings/settings';
import { space } from '../theme/tokens';
import { Button } from '../ui/Button';
import { Choice } from '../ui/Choice';
import { Header } from '../ui/Header';
import { Pills } from '../ui/Pills';
import { Screen } from '../ui/Screen';
import { Sheet } from '../ui/Sheet';
import { Text } from '../ui/Text';
import { Toggle } from '../ui/Toggle';
import { ConnectionLine } from './ConnectionLine';

const APPEARANCES: { key: Appearance; label: string }[] = [
  { key: 'system', label: 'System' },
  { key: 'dark', label: 'Dark' },
  { key: 'light', label: 'Light' },
];
const SIZES: { key: TextSize; label: string }[] = [
  { key: 'small', label: 'Small' },
  { key: 'standard', label: 'Standard' },
  { key: 'large', label: 'Large' },
  { key: 'largest', label: 'Largest' },
];

export function SettingsScreen() {
  const { settings, change } = useSettings();
  const { record, unpair } = useLink();
  const notify = useNotify();
  const [asking, setAsking] = useState(false);
  return (
    <Screen>
      <Header title="Settings" />
      <ConnectionLine />
      <ScrollView contentContainerStyle={styles.body}>
        <View>
          <Text kind="row" style={styles.label}>
            Appearance
          </Text>
          <Pills pills={APPEARANCES} chosen={settings.appearance} onChoose={(appearance) => change({ appearance })} />
        </View>
        <View>
          <Text kind="row" style={styles.label}>
            Text size
          </Text>
          <Pills pills={SIZES} chosen={settings.textSize} onChoose={(textSize) => change({ textSize })} />
        </View>
        <View style={styles.rows}>
          <Toggle title="Wrap code lines" on={settings.wrapCode} onChange={(wrapCode) => change({ wrapCode })} />
          <Toggle title="Vibrate on touch" on={settings.haptics} onChange={(haptics) => change({ haptics })} />
          <Toggle
            title="Notify me about replies and waiting items"
            line={notify.blocked ? "Notifications are off in the phone's settings." : 'Checks about every 15 minutes while the app is closed.'}
            on={settings.notify}
            onChange={(on) => void notify.set(on)}
          />
        </View>
        <View style={styles.rows}>
          <Choice title="Unpair this phone" line={record.daemonName} tone="error" onPress={() => setAsking(true)} />
        </View>
        <Text kind="small" tone="dim" style={styles.version}>
          {`Version ${Constants.expoConfig?.version ?? ''}`}
        </Text>
      </ScrollView>
      <Sheet open={asking} title={`Unpair from ${record.daemonName}?`} line="You need a new code to pair again." onClose={() => setAsking(false)}>
        <View style={styles.confirm}>
          <Button
            label="Unpair this phone"
            look="danger"
            onPress={() => {
              setAsking(false);
              unpair();
            }}
          />
          <Button label="Stay paired" onPress={() => setAsking(false)} />
        </View>
      </Sheet>
    </Screen>
  );
}

const styles = StyleSheet.create({
  body: { gap: space.lg, paddingTop: space.sm, paddingBottom: space.xl },
  label: { paddingHorizontal: space.lg },
  rows: { paddingHorizontal: space.sm },
  version: { paddingHorizontal: space.lg },
  confirm: { gap: space.sm, paddingHorizontal: space.sm },
});
