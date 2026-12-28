import { useCallback, useState } from 'react';
import { ActivityIndicator, FlatList, Pressable, StyleSheet, Text, View } from 'react-native';
import { moment } from '../format/clock';
import type { Project } from '../gateway/protocol';
import { color, radius, space, touchTarget, type } from '../theme/tokens';
import type { WaitingEntry } from '../waiting/items';
import { useWaiting } from '../waiting/useWaiting';
import { ConnectionStatus, type ConnectionProps } from './ConnectionStatus';
import { ScreenHeader } from './ScreenHeader';
import { useBackButton } from './useBackButton';
import { WaitingEntryScreen } from './WaitingEntryScreen';

type Props = ConnectionProps & { onBack: () => void; onOpenChat: (project: Project) => void };

function EntryRow({ entry, onOpen }: { entry: WaitingEntry; onOpen: () => void }) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${entry.label}, ${entry.projectName}`}
      onPress={onOpen}
      style={({ pressed }) => [styles.row, pressed && styles.pressed]}
    >
      <View style={[styles.rowText, styles.rowLines]}>
        <View style={styles.rowTop}>
          <Text style={[type.strong, styles.ink, styles.rowText]}>{entry.label}</Text>
          <Text style={styles.small}>{moment(entry.since, Date.now())}</Text>
        </View>
        <Text style={styles.small}>{entry.projectName}</Text>
        <Text style={styles.ink} numberOfLines={3}>
          {entry.title}
        </Text>
      </View>
      <Text style={styles.chevron}>›</Text>
    </Pressable>
  );
}

export function WaitingScreen({ onBack, onOpenChat, ...connection }: Props) {
  const { client, listedAt, projects } = connection.snapshot;
  const { entries, problem, reload } = useWaiting(client, listedAt);
  const [opened, setOpened] = useState<WaitingEntry | null>(null);
  const close = useCallback(() => setOpened(null), []);
  useBackButton(opened === null ? null : close);

  if (opened !== null) {
    const project = projects?.find((listed) => listed.project === opened.project);
    return (
      <WaitingEntryScreen
        {...connection}
        entry={opened}
        waits={entries?.some((entry) => entry.id === opened.id) ?? true}
        onBack={close}
        onSettled={() => {
          close();
          reload();
        }}
        onRefused={reload}
        onOpenChat={project === undefined ? null : () => onOpenChat(project)}
      />
    );
  }
  return (
    <View style={styles.screen}>
      <ScreenHeader title="Waiting on you" backLabel="Back" onBack={onBack} />
      {connection.snapshot.phase === 'connected' ? null : (
        <View style={styles.banner}>
          <ConnectionStatus {...connection} />
        </View>
      )}
      {problem === null || client === null ? null : (
        <View style={styles.banner}>
          <Text style={styles.error}>{problem}</Text>
        </View>
      )}
      {entries === null ? (
        <View style={styles.center}>{problem === null ? <ActivityIndicator color={color.accent} /> : null}</View>
      ) : (
        <FlatList
          style={styles.list}
          contentContainerStyle={styles.listBody}
          data={entries}
          keyExtractor={(entry) => entry.id}
          renderItem={({ item }) => <EntryRow entry={item} onOpen={() => setOpened(item)} />}
          ListEmptyComponent={<Text style={styles.muted}>Nothing is waiting.</Text>}
        />
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: color.bg },
  ink: { ...type.body, color: color.ink },
  muted: { ...type.body, color: color.muted },
  small: { ...type.small, color: color.muted },
  error: { ...type.body, color: color.danger },
  banner: { marginHorizontal: space.md, padding: space.md, borderRadius: radius, backgroundColor: color.field },
  center: { flex: 1, alignItems: 'center', justifyContent: 'center' },
  list: { flex: 1 },
  listBody: { paddingHorizontal: space.md, paddingBottom: space.lg },
  row: { flexDirection: 'row', alignItems: 'center', gap: space.md, minHeight: touchTarget, paddingVertical: space.md },
  rowTop: { flexDirection: 'row', alignItems: 'baseline', gap: space.sm },
  rowText: { flex: 1 },
  rowLines: { gap: space.xs },
  pressed: { opacity: 0.6 },
  chevron: { ...type.title, color: color.muted },
});
