import { StyleSheet, View } from 'react-native';
import Animated, { useAnimatedStyle, withTiming } from 'react-native-reanimated';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Tap } from './Tap';
import { Text } from './Text';

const TRAVEL = 18;

type Props = { title: string; line?: string; on: boolean; onChange: (on: boolean) => void };

export function Toggle({ title, line, on, onChange }: Props) {
  const styles = useStyles();
  const knob = useAnimatedStyle(() => ({ transform: [{ translateX: withTiming(on ? TRAVEL : 0, { duration: 140 }) }] }));
  return (
    <Tap label={title} role="switch" checked={on} onPress={() => onChange(!on)} style={styles.row}>
      <View style={styles.words}>
        <Text kind="row">{title}</Text>
        {line === undefined ? null : (
          <Text kind="small" tone="dim">
            {line}
          </Text>
        )}
      </View>
      <View style={[styles.track, on && styles.trackOn]}>
        <Animated.View style={[styles.knob, on && styles.knobOn, knob]} />
      </View>
    </Tap>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    row: { flexDirection: 'row', alignItems: 'center', gap: space.md, minHeight: touchTarget + 4, padding: space.sm, borderRadius: radius.md },
    words: { flex: 1, gap: 2 },
    track: { width: 46, height: 28, padding: 4, borderRadius: radius.pill, backgroundColor: color.selected },
    trackOn: { backgroundColor: color.primary },
    knob: { width: 20, height: 20, borderRadius: radius.pill, backgroundColor: color.dim },
    knobOn: { backgroundColor: color.onPrimary },
  }),
);
