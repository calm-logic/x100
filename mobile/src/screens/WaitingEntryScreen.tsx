import { ChevronRight } from 'lucide-react-native';
import { useRef, useState } from 'react';
import { ScrollView, StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import type { GatewayClient } from '../gateway/client';
import type { GatewayError } from '../gateway/errors';
import type { OfTask } from '../gateway/protocol';
import { useLink } from '../link/context';
import { Markdown } from '../markdown/Markdown';
import { useGo, type ScreenProps } from '../navigation/routes';
import { useWaiting } from '../project/reads';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Button } from '../ui/Button';
import { Field } from '../ui/Field';
import { Header } from '../ui/Header';
import { Icon } from '../ui/Icon';
import { Empty, Problem } from '../ui/Notice';
import { Screen } from '../ui/Screen';
import { RowSkeleton } from '../ui/Skeleton';
import { Tap } from '../ui/Tap';
import { Text, type Tone } from '../ui/Text';
import { useToast } from '../ui/Toast';
import { Typing } from '../ui/Typing';
import { entryAt, type Risk, type WaitingEntry, type Way } from '../waiting/items';
import { MAX_NOTE_CHARS, NOT_WAITING, sendBack, settle, settleProblem } from '../waiting/settle';
import { ConnectionLine } from './ConnectionLine';

const RISKS: Record<Risk, { word: string; tone: Tone }> = {
  low: { word: 'Low risk', tone: 'muted' },
  medium: { word: 'Medium risk', tone: 'ask' },
  high: { word: 'High risk', tone: 'error' },
};

const SETTLED: Record<string, string> = { Approve: 'Approved', Deny: 'Denied', 'Check again': 'Checking again', Resume: 'Resumed' };

function Entry({ entry, waits, onSettled, onRefused }: { entry: WaitingEntry; waits: boolean; onSettled: (said: string) => void; onRefused: () => void }) {
  const styles = useStyles();
  const go = useGo();
  const { bottom } = useSafeAreaInsets();
  const { client } = useLink();
  const [busy, setBusy] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [returning, setReturning] = useState<OfTask | null>(null);
  const [note, setNote] = useState('');
  const asked = useRef(false);
  const gone = !waits && busy === null;

  async function run(label: string, said: string, ask: (client: GatewayClient) => Promise<GatewayError | null>) {
    if (client === null || asked.current) {
      return;
    }
    asked.current = true;
    setBusy(label);
    setProblem(null);
    const failed = await ask(client);
    asked.current = false;
    setBusy(null);
    if (failed === null) {
      onSettled(said);
      return;
    }
    setProblem(settleProblem(failed));
    onRefused();
  }

  function wayButton(way: Way, index: number) {
    const look = index === 0 ? 'filled' : 'quiet';
    const off = client === null || busy !== null;
    if (way.way === 'chat') {
      return <Button label="Open the chat" look={look} onPress={() => go.navigate('Chat', { project: entry.project, message: way.message ?? undefined })} />;
    }
    if (way.way === 'send_back') {
      return <Button label="Send back" look={look} disabled={off} onPress={() => setReturning(way.merge)} />;
    }
    const { label, request } = way;
    return <Button label={label} look={look} busy={busy === label} disabled={off} onPress={() => void run(label, SETTLED[label] ?? label, (live) => settle(live, request))} />;
  }

  return (
    <Typing>
      <ScrollView style={styles.fill} contentContainerStyle={styles.body} keyboardShouldPersistTaps="handled">
        <Text kind="title" selectable>
          {entry.title}
        </Text>
        {entry.detail === null ? null : entry.kind === 'merge' ? (
          <Markdown text={entry.detail} />
        ) : (
          <Text kind="code" tone="body" selectable style={styles.literal}>
            {entry.detail}
          </Text>
        )}
        {entry.risk === null ? null : (
          <Text kind="row" tone={RISKS[entry.risk].tone}>
            {RISKS[entry.risk].word}
          </Text>
        )}
        {entry.why === null ? null : (
          <Text tone="muted" selectable>
            {entry.why}
          </Text>
        )}
        {entry.kind !== 'merge' || entry.task === null ? null : (
          <Tap label="See the changes" onPress={() => go.navigate('Merge', { project: entry.project, task: entry.task ?? '' })} style={styles.link}>
            <Text kind="row" style={styles.fill}>
              See the changes
            </Text>
            <Icon of={ChevronRight} size={18} tone="dim" />
          </Tap>
        )}
        {returning === null || gone ? null : (
          <Field label="What should change?" tall value={note} onChangeText={setNote} editable={busy === null} autoFocus maxLength={MAX_NOTE_CHARS} />
        )}
      </ScrollView>
      <View style={[styles.foot, { paddingBottom: bottom + space.md }]}>
        {gone ? <Text tone="muted">{NOT_WAITING}</Text> : entry.note === null ? null : <Text kind="small" tone="muted">{entry.note}</Text>}
        {problem === null || gone ? null : (
          <Text kind="small" tone="error" accessibilityLiveRegion="polite">
            {problem}
          </Text>
        )}
        {gone ? null : (
          <View style={styles.buttons}>
            {returning === null ? (
              entry.ways.map((way, index) => (
                <View key={index} style={styles.fill}>
                  {wayButton(way, index)}
                </View>
              ))
            ) : (
              <>
                <View style={styles.fill}>
                  <Button label="Cancel" disabled={busy !== null} onPress={() => setReturning(null)} />
                </View>
                <View style={styles.fill}>
                  <Button
                    label="Send back"
                    look="filled"
                    busy={busy !== null}
                    disabled={client === null || note.trim() === ''}
                    onPress={() => void run('Send back', 'Sent back', (live) => sendBack(live, returning, note.trim()))}
                  />
                </View>
              </>
            )}
          </View>
        )}
      </View>
    </Typing>
  );
}

export function WaitingEntryScreen({ route, navigation }: ScreenProps<'WaitingEntry'>) {
  const { value, problem, reload, refresh } = useWaiting();
  const { refresh: refreshProjects } = useLink();
  const { say } = useToast();
  const seen = useRef<WaitingEntry | null>(null);
  const live = entryAt(value ?? [], route.params);
  seen.current = live ?? seen.current;
  const entry = seen.current;
  return (
    <Screen>
      <Header title={entry?.label ?? 'Waiting on you'} line={entry?.projectName} onBack={() => navigation.goBack()} />
      <ConnectionLine />
      {entry !== null ? (
        <Entry
          key={entry.id}
          entry={entry}
          waits={live !== null}
          onSettled={(said) => {
            say(said);
            void refresh();
            void refreshProjects();
            navigation.goBack();
          }}
          onRefused={() => void refresh()}
        />
      ) : value !== null ? (
        <Empty text={NOT_WAITING} />
      ) : problem !== null ? (
        <Problem text={problem} onRetry={reload} />
      ) : (
        <RowSkeleton />
      )}
    </Screen>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    fill: { flex: 1 },
    body: { padding: space.lg, gap: space.lg },
    literal: { padding: space.md, borderRadius: radius.md, backgroundColor: color.raised, overflow: 'hidden' },
    link: { flexDirection: 'row', alignItems: 'center', minHeight: touchTarget + 4, paddingHorizontal: space.lg, borderRadius: radius.lg, backgroundColor: color.raised },
    foot: { gap: space.sm, paddingHorizontal: space.lg, paddingTop: space.md },
    buttons: { flexDirection: 'row', gap: space.sm },
  }),
);
