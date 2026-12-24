import { FlatList, Pressable, StyleSheet, Text, View } from 'react-native';
import { clock } from '../format/clock';
import type { Project } from '../gateway/protocol';
import { problemText } from '../link/messages';
import type { LinkSnapshot, UnpairReason } from '../link/session';
import { useLinkSession } from '../link/useLinkSession';
import type { DeviceRecord } from '../pairing/store';
import { color, radius, space, touchTarget, type } from '../theme/tokens';

function connectionLine(snapshot: LinkSnapshot, now: number): string {
  if (snapshot.phase === 'connected') {
    return 'Connected';
  }
  if (snapshot.phase === 'failed') {
    return 'Stopped';
  }
  if (snapshot.phase === 'retrying' && snapshot.retryAt !== null) {
    const seconds = Math.max(0, Math.ceil((snapshot.retryAt - now) / 1000));
    return `Attempt ${snapshot.attempt} in ${seconds} s`;
  }
  return snapshot.attempt > 1 ? `Connecting, attempt ${snapshot.attempt}` : 'Connecting';
}

function ProjectRow({ project }: { project: Project }) {
  return (
    <View style={styles.row} accessibilityLabel={`${project.name}, ${project.live ? 'live' : 'idle'}`}>
      <View style={[styles.marker, project.live ? styles.live : styles.idle]} />
      <View style={styles.rowText}>
        <Text style={[type.strong, styles.ink]} numberOfLines={2}>
          {project.name}
        </Text>
        <Text style={styles.muted}>{project.live ? 'Live' : 'Idle'}</Text>
      </View>
    </View>
  );
}

export function ProjectsScreen({ record, onUnpaired }: { record: DeviceRecord; onUnpaired: (reason: UnpairReason) => void }) {
  const { snapshot, now, retryNow } = useLinkSession(record, onUnpaired);
  const lastKnownAt = snapshot.current ? null : snapshot.listedAt;
  return (
    <View style={styles.body}>
      <Text style={[styles.heading, type.heading]}>Projects</Text>
      <Text style={styles.muted}>{record.daemonName}</Text>
      {snapshot.fixture ? <Text style={styles.muted}>Fixture: stand-in gateway</Text> : null}
      {snapshot.phase === 'auth_failed' ? null : (
        <View style={styles.connection}>
          <Text style={styles.muted}>{connectionLine(snapshot, now)}</Text>
          {snapshot.problem === null ? null : <Text style={styles.error}>{problemText(snapshot.problem)}</Text>}
          {snapshot.phase === 'retrying' ? (
            <Pressable accessibilityRole="button" accessibilityLabel="Try now" onPress={retryNow} style={styles.retry}>
              <Text style={[type.strong, styles.accent]}>Try now</Text>
            </Pressable>
          ) : null}
        </View>
      )}
      {lastKnownAt === null ? null : (
        <View style={styles.banner}>
          <Text style={[type.strong, styles.ink]}>Not current</Text>
          <Text style={styles.muted}>Last known list from {clock(lastKnownAt)}.</Text>
        </View>
      )}
      {snapshot.projects === null ? null : (
        <FlatList
          style={styles.list}
          data={snapshot.projects}
          keyExtractor={(project) => project.project}
          renderItem={({ item }) => <ProjectRow project={item} />}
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
  accent: { color: color.accent },
  error: { ...type.body, color: color.danger },
  connection: { gap: space.xs },
  retry: {
    alignSelf: 'flex-start',
    minHeight: touchTarget,
    justifyContent: 'center',
  },
  banner: {
    gap: space.xs,
    padding: space.md,
    borderRadius: radius,
    backgroundColor: color.field,
  },
  list: { flex: 1 },
  row: {
    flexDirection: 'row',
    alignItems: 'flex-start',
    gap: space.md,
    paddingVertical: space.md,
  },
  marker: { width: 10, height: 10, borderRadius: 5, marginTop: 7 },
  live: { backgroundColor: color.accent },
  idle: { backgroundColor: color.muted },
  rowText: { flex: 1, gap: space.xs },
});
