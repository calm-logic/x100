import { useEffect } from 'react';
import Animated, { cancelAnimation, Easing, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { useTheme } from '../theme/ThemeProvider';
import { toneColor, type Tone } from './Text';

const TURN_MS = 1800;

export function Spinner({ size = 14, tone = 'text' }: { size?: number; tone?: Tone }) {
  const { color } = useTheme();
  const still = useReducedMotion();
  const turn = useSharedValue(0);

  useEffect(() => {
    if (still) {
      return;
    }
    turn.value = withRepeat(withTiming(1, { duration: TURN_MS, easing: Easing.inOut(Easing.cubic) }), -1);
    return () => cancelAnimation(turn);
  }, [still, turn]);

  const shape = useAnimatedStyle(() => {
    const round = Math.abs(Math.sin(turn.value * Math.PI));
    return {
      borderRadius: (size / 2) * (0.25 + 0.75 * round),
      transform: [{ rotate: `${turn.value * 180}deg` }, { scale: 0.72 + 0.2 * round }],
    };
  });

  return (
    <Animated.View
      accessibilityElementsHidden
      importantForAccessibility="no"
      style={[{ width: size, height: size, borderWidth: Math.max(1.5, size / 8), borderColor: toneColor(color, tone) }, shape]}
    />
  );
}
