import { useRef, useState } from 'react';
import { ActivityIndicator, KeyboardAvoidingView, Platform, Pressable, ScrollView, StyleSheet, Text, TextInput, View } from 'react-native';
import type { GatewayClient } from '../gateway/client';
import type { GatewayError } from '../gateway/errors';
import type { OfTask } from '../gateway/protocol';
import { color, radius, space, touchTarget, type } from '../theme/tokens';
import type { Way, WaitingEntry } from '../waiting/items';
import { MAX_NOTE_CHARS, NOT_WAITING, sendBack, settle, settleProblem } from '../waiting/settle';
import { ConnectionStatus, type ConnectionProps } from './ConnectionStatus';
import { MessageText } from './MessageText';
import { ScreenHeader } from './ScreenHeader';

type Props = ConnectionProps & {
  entry: WaitingEntry;
  waits: boolean;
  onBack: () => void;
  onSettled: () => void;
  onRefused: () => void;
  onOpenChat: (() => void) | null;
};

type ButtonProps = { label: string; filled: boolean; disabled: boolean; onPress: () => void };

function Button({ label, filled, disabled, onPress }: ButtonProps) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [styles.button, filled && styles.filled, (pressed || disabled) && styles.dim]}
    >
      <Text style={[type.strong, filled ? styles.filledText : styles.buttonText]}>{label}</Text>
    </Pressable>
  );
}

export function WaitingEntryScreen({ entry, waits, onBack, onSettled, onRefused, onOpenChat, ...connection }: Props) {
  const { client } = connection.snapshot;
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const [returning, setReturning] = useState<OfTask | null>(null);
  const [note, setNote] = useState('');
  const asked = useRef(false);
  const gone = !waits && !busy;

  async function run(ask: (client: GatewayClient) => Promise<GatewayError | null>) {
    if (client === null || asked.current) {
      return;
    }
    asked.current = true;
    setBusy(true);
    setProblem(null);
    const failed = await ask(client);
    asked.current = false;
    setBusy(false);
    if (failed === null) {
      onSettled();
      return;
    }
    setProblem(settleProblem(failed));
    onRefused();
  }

  function wayButton(way: Way, index: number) {
    const filled = index === 0;
    if (way.way === 'chat') {
      return <Button key="chat" label="Open the chat" filled={filled} disabled={onOpenChat === null} onPress={() => onOpenChat?.()} />;
    }
    if (way.way === 'send_back') {
      return <Button key="send_back" label="Send back" filled={filled} disabled={client === null || busy} onPress={() => setReturning(way.merge)} />;
    }
    return (
      <Button
        key={way.label}
        label={way.label}
        filled={filled}
        disabled={client === null || busy}
        onPress={() => void run((live) => settle(live, way.request))}
      />
    );
  }

  return (
    <KeyboardAvoidingView style={styles.screen} behavior="padding">
      <ScreenHeader title={entry.label} line={entry.projectName} backLabel="Back" onBack={onBack} />
      {connection.snapshot.phase === 'connected' ? null : (
        <View style={styles.banner}>
          <ConnectionStatus {...connection} />
        </View>
      )}
      <ScrollView style={styles.scroll} contentContainerStyle={styles.body} keyboardShouldPersistTaps="handled">
        <Text selectable style={styles.ink}>
          {entry.title}
        </Text>
        {entry.detail === null ? null : entry.kind === 'merge' ? (
          <MessageText text={entry.detail} />
        ) : (
          <Text selectable style={styles.literal}>
            {entry.detail}
          </Text>
        )}
        {entry.why === null ? null : (
          <Text selectable style={styles.muted}>
            {entry.why}
          </Text>
        )}
      </ScrollView>
      <View style={styles.foot}>
        {problem === null || gone ? null : <Text style={styles.error}>{problem}</Text>}
        {gone ? (
          <Text style={styles.muted}>{NOT_WAITING}</Text>
        ) : (
          <>
            {entry.note === null ? null : <Text style={styles.muted}>{entry.note}</Text>}
            {returning === null ? null : (
              <TextInput
                style={styles.input}
                value={note}
                onChangeText={setNote}
                editable={!busy}
                autoFocus
                multiline
                maxLength={MAX_NOTE_CHARS}
                placeholder="What should change?"
                placeholderTextColor={color.muted}
                accessibilityLabel="What should change?"
              />
            )}
            <View style={styles.buttons}>
              {busy ? (
                <View style={styles.button}>
                  <ActivityIndicator color={color.accent} />
                </View>
              ) : returning === null ? (
                entry.ways.map(wayButton)
              ) : (
                <>
                  <Button label="Send back" filled disabled={client === null} onPress={() => void run((live) => sendBack(live, returning, note.trim()))} />
                  <Button label="Cancel" filled={false} disabled={false} onPress={() => setReturning(null)} />
                </>
              )}
            </View>
          </>
        )}
      </View>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: color.bg },
  banner: { marginHorizontal: space.md, padding: space.md, borderRadius: radius, backgroundColor: color.field },
  scroll: { flex: 1 },
  body: { padding: space.md, gap: space.md },
  ink: { ...type.body, color: color.ink },
  muted: { ...type.body, color: color.muted },
  error: { ...type.body, color: color.danger },
  literal: {
    fontFamily: Platform.select({ ios: 'Menlo', default: 'monospace' }),
    fontSize: 14,
    lineHeight: 20,
    padding: space.md,
    borderRadius: radius,
    backgroundColor: color.field,
    color: color.ink,
  },
  foot: { gap: space.sm, padding: space.md, backgroundColor: color.surface },
  buttons: { flexDirection: 'row', gap: space.sm },
  button: {
    flex: 1,
    minHeight: touchTarget,
    alignItems: 'center',
    justifyContent: 'center',
    borderRadius: radius,
    backgroundColor: color.field,
  },
  filled: { backgroundColor: color.accent },
  buttonText: { color: color.ink },
  filledText: { color: color.accentInk },
  dim: { opacity: 0.5 },
  input: {
    ...type.body,
    minHeight: touchTarget,
    maxHeight: 140,
    padding: space.md,
    borderRadius: radius,
    backgroundColor: color.field,
    color: color.ink,
  },
});
