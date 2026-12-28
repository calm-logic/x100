import { useRef, useState } from 'react';
import { ActivityIndicator, FlatList, KeyboardAvoidingView, Pressable, StyleSheet, Text, TextInput, View } from 'react-native';
import { openQuestions, type ChatRow, type Choice, type MessageRow } from '../chat/rows';
import { MAX_MESSAGE_CHARS, sendMessage, sendProblem } from '../chat/send';
import { useChat } from '../chat/useChat';
import { moment } from '../format/clock';
import type { Project } from '../gateway/protocol';
import { color, radius, space, touchTarget, type } from '../theme/tokens';
import { ConnectionStatus, type ConnectionProps } from './ConnectionStatus';
import { MessageText } from './MessageText';

type Props = ConnectionProps & { project: Project; onBack: () => void };
type Answer = (row: MessageRow, choice: Choice) => void;

const SPEAKER = { you: 'You', lead: 'Lead', x100: 'x100' } as const;

function ChoiceButton({ choice, disabled, onPress }: { choice: Choice; disabled: boolean; onPress: () => void }) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={choice.label}
      accessibilityState={{ disabled }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [styles.choice, (pressed || disabled) && styles.dim]}
    >
      <Text style={[type.strong, styles.ink]}>{choice.recommended ? `${choice.label} (recommended)` : choice.label}</Text>
      <Text style={styles.muted}>{choice.description}</Text>
    </Pressable>
  );
}

function Message({ row, open, disabled, onAnswer }: { row: MessageRow; open: boolean; disabled: boolean; onAnswer: Answer }) {
  if (row.from === 'you') {
    return (
      <View style={styles.mine}>
        <Text selectable style={styles.mineText}>
          {row.text}
        </Text>
        <Text style={styles.mineTime}>{moment(row.at, Date.now())}</Text>
      </View>
    );
  }
  return (
    <View style={styles.entry}>
      <Text style={styles.small}>{`${SPEAKER[row.from]} · ${moment(row.at, Date.now())}`}</Text>
      <MessageText text={row.text} />
      {open
        ? row.question?.options.map((choice) => (
            <ChoiceButton key={choice.label} choice={choice} disabled={disabled} onPress={() => onAnswer(row, choice)} />
          ))
        : null}
    </View>
  );
}

function Notice({ title, at, text }: { title: string; at: number; text: string }) {
  return (
    <View style={styles.notice}>
      <Text style={[type.strong, styles.ink]}>{title}</Text>
      <MessageText text={text} />
      <Text style={styles.small}>{moment(at, Date.now())}</Text>
    </View>
  );
}

export function ChatScreen({ project, onBack, ...connection }: Props) {
  const { client, current } = connection.snapshot;
  const { chat, reload } = useChat(project.project, client);
  const [draft, setDraft] = useState('');
  const [sending, setSending] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const busy = useRef(false);

  const rows = chat.rows ?? [];
  const questions = openQuestions(rows);
  const openIds = new Set(questions.map((row) => row.id));
  const answering = questions[0] ?? null;
  const cannotSend = client === null || sending || chat.rows === null;
  const empty = draft.trim() === '';

  async function send(body: string, inReplyTo: string | null): Promise<boolean> {
    if (client === null || busy.current) {
      return false;
    }
    busy.current = true;
    setSending(true);
    setProblem(null);
    const failed = await sendMessage(client, project.project, body, inReplyTo);
    busy.current = false;
    setSending(false);
    setProblem(failed === null ? null : sendProblem(failed));
    return failed === null;
  }

  async function sendDraft() {
    if (await send(draft.trim(), answering?.message ?? null)) {
      setDraft('');
    }
  }

  function renderRow({ item }: { item: ChatRow }) {
    if (item.kind === 'report') {
      return <Notice title={item.completed ? 'Work finished' : 'Work failed'} at={item.at} text={item.summary} />;
    }
    if (item.kind === 'need') {
      return <Notice title="Needs you" at={item.at} text="Open this project on the desktop to settle it." />;
    }
    return (
      <Message
        row={item}
        open={openIds.has(item.id)}
        disabled={cannotSend}
        onAnswer={(row, choice) => void send(choice.label, row.message)}
      />
    );
  }

  return (
    <KeyboardAvoidingView style={styles.screen} behavior="padding">
      <View style={styles.header}>
        <Pressable accessibilityRole="button" accessibilityLabel="Back to projects" onPress={onBack} style={styles.back}>
          <Text style={styles.backText}>‹</Text>
        </Pressable>
        <View style={styles.title}>
          <Text style={[type.strong, styles.ink]} numberOfLines={1}>
            {project.name}
          </Text>
          <Text style={styles.small}>{current ? (project.live ? 'Working' : 'Idle') : 'Not current'}</Text>
        </View>
      </View>
      {connection.snapshot.phase === 'connected' ? null : (
        <View style={styles.banner}>
          <ConnectionStatus {...connection} />
        </View>
      )}
      {chat.problem === null || client === null ? null : (
        <View style={styles.banner}>
          <Text style={styles.error}>The chat did not load.</Text>
          <Pressable accessibilityRole="button" accessibilityLabel="Load again" onPress={reload} style={styles.reload}>
            <Text style={[type.strong, styles.ink]}>Load again</Text>
          </Pressable>
        </View>
      )}
      {chat.rows === null ? (
        <View style={styles.center}>{chat.problem === null ? <ActivityIndicator color={color.accent} /> : null}</View>
      ) : rows.length === 0 ? (
        <View style={styles.center}>
          <Text style={styles.muted}>No messages yet.</Text>
        </View>
      ) : (
        <FlatList
          inverted
          style={styles.list}
          contentContainerStyle={styles.listBody}
          data={[...rows].reverse()}
          keyExtractor={(row) => row.id}
          renderItem={renderRow}
          keyboardShouldPersistTaps="handled"
        />
      )}
      <View style={styles.composer}>
        {problem === null ? null : <Text style={styles.error}>{problem}</Text>}
        {answering === null ? null : (
          <Text style={styles.small} numberOfLines={1}>{`Answering: ${answering.question.header}`}</Text>
        )}
        <View style={styles.composerRow}>
          <TextInput
            style={styles.input}
            value={draft}
            onChangeText={setDraft}
            editable={!sending}
            multiline
            maxLength={MAX_MESSAGE_CHARS}
            placeholder={answering === null ? 'Message the lead' : 'Your answer'}
            placeholderTextColor={color.muted}
            accessibilityLabel="Message"
          />
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Send"
            accessibilityState={{ disabled: cannotSend || empty }}
            disabled={cannotSend || empty}
            onPress={() => void sendDraft()}
            style={({ pressed }) => [styles.send, (pressed || cannotSend || empty) && styles.dim]}
          >
            {sending ? <ActivityIndicator color={color.accentInk} /> : <Text style={[type.strong, styles.sendText]}>Send</Text>}
          </Pressable>
        </View>
      </View>
    </KeyboardAvoidingView>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: color.bg },
  header: { flexDirection: 'row', alignItems: 'center', gap: space.xs, paddingRight: space.md, paddingVertical: space.xs },
  back: { width: touchTarget, height: touchTarget, alignItems: 'center', justifyContent: 'center' },
  backText: { fontSize: 32, lineHeight: 36, color: color.ink },
  title: { flex: 1 },
  ink: { color: color.ink },
  muted: { ...type.body, color: color.muted },
  small: { ...type.small, color: color.muted },
  error: { ...type.body, color: color.danger },
  banner: { marginHorizontal: space.md, padding: space.md, borderRadius: radius, backgroundColor: color.field },
  reload: { alignSelf: 'flex-start', minHeight: touchTarget, justifyContent: 'center' },
  center: { flex: 1, alignItems: 'center', justifyContent: 'center' },
  list: { flex: 1 },
  listBody: { padding: space.md, gap: space.lg },
  entry: { gap: space.xs },
  mine: {
    alignSelf: 'flex-end',
    maxWidth: '85%',
    gap: space.xs,
    paddingHorizontal: space.md,
    paddingVertical: space.sm,
    borderRadius: radius,
    backgroundColor: color.accent,
  },
  mineText: { ...type.body, color: color.accentInk },
  mineTime: { ...type.small, color: color.accentInk, opacity: 0.7, alignSelf: 'flex-end' },
  notice: { gap: space.xs, padding: space.md, borderRadius: radius, backgroundColor: color.field },
  choice: { minHeight: touchTarget, marginTop: space.xs, padding: space.md, borderRadius: radius, backgroundColor: color.surface },
  dim: { opacity: 0.5 },
  composer: { gap: space.xs, paddingHorizontal: space.md, paddingVertical: space.sm, backgroundColor: color.surface },
  composerRow: { flexDirection: 'row', alignItems: 'flex-end', gap: space.sm },
  input: {
    ...type.body,
    flex: 1,
    minHeight: touchTarget,
    maxHeight: 140,
    paddingHorizontal: space.md,
    paddingVertical: 12,
    borderRadius: radius,
    backgroundColor: color.field,
    color: color.ink,
  },
  send: {
    minWidth: 72,
    height: touchTarget,
    alignItems: 'center',
    justifyContent: 'center',
    borderRadius: radius,
    backgroundColor: color.accent,
  },
  sendText: { color: color.accentInk },
});
