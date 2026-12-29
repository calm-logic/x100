import Constants from 'expo-constants';
import { useState } from 'react';
import { ScrollView, StyleSheet, View } from 'react-native';
import { useLinks, type Link } from '../link/context';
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
import { AnyConnectionLine } from './ConnectionLine';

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

function stateOf({ snapshot: { phase } }: Link): string {
  if (phase === 'connected') {
    return 'Connected';
  }
  return phase === 'connecting' ? 'Connecting' : 'Offline';
}

export function SettingsScreen() {
  const { settings, change } = useSettings();
  const { all, several, unpair } = useLinks();
  const paired = all.find((link) => link.computer.paired) ?? all[0];
  const notify = useNotify();
  const [asking, setAsking] = useState(false);
  return (
    <Screen>
      <Header title="Settings" />
      <AnyConnectionLine />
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
        {several ? (
          <View>
            <Text kind="row" style={styles.label}>
              Computers
            </Text>
            {all.map((link) => (
              <View key={link.computer.id} accessible accessibilityLabel={`${link.computer.name}, ${stateOf(link)}`} style={styles.computer}>
                <Text kind="body" numberOfLines={1} style={styles.name}>
                  {link.computer.name}
                </Text>
                <Text kind="small" tone="dim">
                  {stateOf(link)}
                </Text>
              </View>
            ))}
          </View>
        ) : null}
        <View style={styles.rows}>
          <Choice title="Unpair this phone" line={several ? undefined : paired.computer.name} tone="error" onPress={() => setAsking(true)} />
        </View>
        <Text kind="small" tone="dim" style={styles.version}>
          {`Version ${Constants.expoConfig?.version ?? ''}`}
        </Text>
      </ScrollView>
      <Sheet open={asking} title={several ? 'Unpair from every computer?' : `Unpair from ${paired.computer.name}?`} line="You need a new code to pair again." onClose={() => setAsking(false)}>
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
  computer: { flexDirection: 'row', alignItems: 'center', gap: space.md, minHeight: 40, paddingHorizontal: space.lg },
  name: { flex: 1 },
  version: { paddingHorizontal: space.lg },
  confirm: { gap: space.sm, paddingHorizontal: space.sm },
});
