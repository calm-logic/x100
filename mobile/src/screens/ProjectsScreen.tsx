import { FlatList, Pressable, StyleSheet, Text, View } from 'react-native';
import { clock } from '../format/clock';
import type { Project } from '../gateway/protocol';
import { color, radius, space, touchTarget, type } from '../theme/tokens';
import { ConnectionStatus, type ConnectionProps } from './ConnectionStatus';

function stateOf(project: Project): string {
  if (project.paused === true) {
    return 'Paused';
  }
  return project.live ? 'Live' : 'Idle';
}

function WaitingRow({ count, onOpen }: { count: number; onOpen: () => void }) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`Waiting on you, ${count}`}
      onPress={onOpen}
      style={({ pressed }) => [styles.waiting, pressed && styles.pressed]}
    >
      <Text style={[type.strong, styles.ink, styles.rowText]}>Waiting on you</Text>
      <Text style={[type.strong, styles.ink]}>{count}</Text>
      <Text style={styles.chevron}>›</Text>
    </Pressable>
  );
}

function ProjectRow({ project, onOpen }: { project: Project; onOpen: () => void }) {
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`${project.name}, ${stateOf(project).toLowerCase()}`}
      onPress={onOpen}
      style={({ pressed }) => [styles.row, pressed && styles.pressed]}
    >
      <View style={[styles.marker, project.live ? styles.live : styles.idle]} />
      <View style={styles.rowText}>
        <Text style={[type.strong, styles.ink]} numberOfLines={2}>
          {project.name}
        </Text>
        <Text style={styles.muted}>{stateOf(project)}</Text>
      </View>
      <Text style={styles.chevron}>›</Text>
    </Pressable>
  );
}

type Props = ConnectionProps & { daemonName: string; onOpen: (project: Project) => void; onOpenWaiting: () => void };

export function ProjectsScreen({ snapshot, now, onRetry, daemonName, onOpen, onOpenWaiting }: Props) {
  const waiting = (snapshot.projects ?? []).filter((project) => !project.archived).reduce((sum, project) => sum + (project.waiting ?? 0), 0);
  const lastKnownAt = snapshot.current ? null : snapshot.listedAt;
  return (
    <View style={styles.body}>
      <Text style={[styles.heading, type.heading]}>Projects</Text>
      <Text style={styles.muted}>{daemonName}</Text>
      {snapshot.fixture ? <Text style={styles.muted}>Fixture: stand-in gateway</Text> : null}
      <ConnectionStatus snapshot={snapshot} now={now} onRetry={onRetry} />
      {lastKnownAt === null ? null : (
        <View style={styles.banner}>
          <Text style={[type.strong, styles.ink]}>Not current</Text>
          <Text style={styles.muted}>Last known list from {clock(lastKnownAt)}.</Text>
        </View>
      )}
      {waiting === 0 ? null : <WaitingRow count={waiting} onOpen={onOpenWaiting} />}
      {snapshot.projects === null ? null : (
        <FlatList
          style={styles.list}
          data={snapshot.projects}
          keyExtractor={(project) => project.project}
          renderItem={({ item }) => <ProjectRow project={item} onOpen={() => onOpen(item)} />}
          ListEmptyComponent={<Text style={styles.muted}>No projects yet. Create one on the desktop.</Text>}
        />
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  body: { flex: 1, padding: space.lg, gap: space.sm, backgroundColor: color.bg },
  heading: { color: color.ink },
  muted: { ...type.body, color: color.muted },
  ink: { color: color.ink },
  banner: {
    gap: space.xs,
    padding: space.md,
    borderRadius: radius,
    backgroundColor: color.field,
  },
  waiting: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: space.md,
    minHeight: touchTarget,
    padding: space.md,
    borderRadius: radius,
    backgroundColor: color.surface,
  },
  list: { flex: 1 },
  row: {
    flexDirection: 'row',
    alignItems: 'flex-start',
    gap: space.md,
    minHeight: touchTarget,
    paddingVertical: space.md,
  },
  pressed: { opacity: 0.6 },
  chevron: { ...type.title, color: color.muted },
  marker: { width: 10, height: 10, borderRadius: 5, marginTop: 7 },
  live: { backgroundColor: color.accent },
  idle: { backgroundColor: color.muted },
  rowText: { flex: 1, gap: space.xs },
});
