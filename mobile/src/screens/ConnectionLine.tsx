import { StyleSheet, View } from 'react-native';
import { moment } from '../format/clock';
import { useLink, useLinks } from '../link/context';
import { problemText } from '../link/messages';
import type { LinkSnapshot } from '../link/session';
import { useClock } from '../link/useLinkSession';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';

function stateLine({ phase, retryAt, attempt }: LinkSnapshot, now: number): string {
  if (phase === 'failed') {
    return 'Not connected';
  }
  if (phase === 'retrying' && retryAt !== null) {
    return `Next try in ${Math.max(0, Math.ceil((retryAt - now) / 1000))} s`;
  }
  return attempt > 1 ? `Connecting, attempt ${attempt}` : 'Connecting';
}

export function ConnectionLine() {
  const styles = useStyles();
  const { snapshot, retry, computer } = useLink();
  const { several } = useLinks();
  const { phase, problem, listedAt } = snapshot;
  const now = useClock(phase === 'retrying');
  if (phase === 'connected' || phase === 'auth_failed') {
    return null;
  }
  return (
    <View style={styles.band} accessibilityLiveRegion="polite">
      {phase === 'connecting' ? <Spinner size={14} tone="ask" /> : null}
      <View style={styles.words}>
        <Text kind="smallStrong">{problem === null ? stateLine(snapshot, now) : problemText(problem, several ? computer.name : null)}</Text>
        {problem === null && listedAt === null ? null : (
          <Text kind="small" tone="dim">
            {problem === null ? `Last updated ${moment(listedAt ?? now, now)}` : stateLine(snapshot, now)}
          </Text>
        )}
      </View>
      {phase === 'retrying' ? (
        <Tap label="Try now" onPress={retry} hitSlop={8} style={styles.retry}>
          <Text kind="smallStrong">Try now</Text>
        </Tap>
      ) : null}
    </View>
  );
}

export function AnyConnectionLine() {
  const { all } = useLinks();
  return all.some(({ snapshot }) => snapshot.phase === 'connected') ? null : <ConnectionLine />;
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    band: {
      flexDirection: 'row',
      alignItems: 'center',
      gap: space.md,
      marginHorizontal: space.lg,
      marginVertical: space.xs,
      paddingHorizontal: space.md,
      paddingVertical: space.sm,
      borderRadius: radius.md,
      backgroundColor: color.raised,
    },
    words: { flex: 1 },
    retry: { paddingHorizontal: space.sm, paddingVertical: space.sm, borderRadius: radius.sm },
  }),
);
