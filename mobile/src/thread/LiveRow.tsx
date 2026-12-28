import { Square } from 'lucide-react-native';
import { StyleSheet, View } from 'react-native';
import { span } from '../format/clock';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Icon } from '../ui/Icon';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { useNow } from '../ui/useNow';

type Props = { doing: string | null; since: number | null; stopping: boolean; onStop?: () => void };

function Timer({ since }: { since: number }) {
  const now = useNow(1000);
  return (
    <Text kind="small" tone="dim" style={tabular}>
      {span(now - since)}
    </Text>
  );
}

const tabular = { fontVariant: ['tabular-nums' as const] };

export function LiveRow({ doing, since, stopping, onStop }: Props) {
  const styles = useStyles();
  return (
    <View style={styles.row}>
      <Spinner size={14} />
      <Text kind="small" tone="muted" numberOfLines={1} style={styles.doing}>
        {stopping ? 'Stopping' : (doing ?? 'Working')}
      </Text>
      {since === null ? null : <Timer since={since} />}
      {onStop === undefined ? null : (
        <Tap label="Stop" disabled={stopping} hitSlop={6} onPress={onStop} style={styles.stop}>
          <Icon of={Square} size={12} />
          <Text kind="smallStrong">Stop</Text>
        </Tap>
      )}
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    row: { flexDirection: 'row', alignItems: 'center', gap: space.sm, minHeight: 40 },
    doing: { flex: 1 },
    stop: { flexDirection: 'row', alignItems: 'center', gap: 6, height: 34, paddingHorizontal: space.md, borderRadius: radius.pill, backgroundColor: color.raised },
  }),
);
