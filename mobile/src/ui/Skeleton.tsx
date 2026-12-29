import { useEffect } from 'react';
import { StyleSheet, View, type DimensionValue } from 'react-native';
import Animated, { cancelAnimation, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';

function Bar({ width, height = 14 }: { width: DimensionValue; height?: number }) {
  const styles = useStyles();
  const still = useReducedMotion();
  const fade = useSharedValue(1);
  useEffect(() => {
    if (still) {
      return;
    }
    fade.value = withRepeat(withTiming(0.45, { duration: 800 }), -1, true);
    return () => cancelAnimation(fade);
  }, [still, fade]);
  const shade = useAnimatedStyle(() => ({ opacity: fade.value }));
  return <Animated.View style={[styles.bar, { width, height }, shade]} />;
}

const ROW_WIDTHS: DimensionValue[] = ['62%', '48%', '70%', '55%', '66%', '44%'];

export function RowSkeleton() {
  const styles = useStyles();
  return (
    <View accessibilityLabel="Loading" style={styles.rows}>
      {ROW_WIDTHS.map((width, index) => (
        <View key={index} style={styles.row}>
          <Bar width={width} />
          <Bar width="34%" height={11} />
        </View>
      ))}
    </View>
  );
}

export function ChatSkeleton() {
  const styles = useStyles();
  return (
    <View accessibilityLabel="Loading" style={styles.chat}>
      <View style={styles.mine}>
        <Bar width={210} height={44} />
      </View>
      <Bar width="88%" />
      <Bar width="94%" />
      <Bar width="52%" />
      <View style={styles.mine}>
        <Bar width={150} height={44} />
      </View>
      <Bar width="90%" />
      <Bar width="64%" />
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    bar: { borderRadius: radius.sm, backgroundColor: color.raised },
    rows: { paddingHorizontal: space.lg },
    row: { height: 68, justifyContent: 'center', gap: space.sm },
    chat: { flex: 1, justifyContent: 'flex-end', gap: space.md, padding: space.lg },
    mine: { alignItems: 'flex-end', paddingVertical: space.md },
  }),
);
