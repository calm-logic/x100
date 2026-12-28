import { Pressable, StyleSheet, Text, View } from 'react-native';
import { problemText } from '../link/messages';
import type { LinkSnapshot } from '../link/session';
import { color, space, touchTarget, type } from '../theme/tokens';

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

export type ConnectionProps = { snapshot: LinkSnapshot; now: number; onRetry: () => void };

export function ConnectionStatus({ snapshot, now, onRetry }: ConnectionProps) {
  if (snapshot.phase === 'auth_failed') {
    return null;
  }
  return (
    <View style={styles.connection}>
      <Text style={styles.muted}>{connectionLine(snapshot, now)}</Text>
      {snapshot.problem === null ? null : <Text style={styles.error}>{problemText(snapshot.problem)}</Text>}
      {snapshot.phase === 'retrying' ? (
        <Pressable accessibilityRole="button" accessibilityLabel="Try now" onPress={onRetry} style={styles.retry}>
          <Text style={[type.strong, styles.accent]}>Try now</Text>
        </Pressable>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  connection: { gap: space.xs },
  muted: { ...type.body, color: color.muted },
  error: { ...type.body, color: color.danger },
  accent: { color: color.accent },
  retry: { alignSelf: 'flex-start', minHeight: touchTarget, justifyContent: 'center' },
});
