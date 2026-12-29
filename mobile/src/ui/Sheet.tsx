import { useEffect, useState, type ReactNode } from 'react';
import { Modal, Pressable, ScrollView, StyleSheet, View, useWindowDimensions } from 'react-native';
import { Gesture, GestureDetector, GestureHandlerRootView } from 'react-native-gesture-handler';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import Animated, { runOnJS, useAnimatedStyle, useSharedValue, withTiming } from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Text } from './Text';

const MOVE_MS = 220;
const CLOSE_AFTER = 90;
const CLOSE_SPEED = 900;

type Props = { open: boolean; title: string; line?: string; onClose: () => void; children: ReactNode };

export function Sheet({ open, title, line, onClose, children }: Props) {
  const styles = useStyles();
  const { bottom } = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const [mounted, setMounted] = useState(open);
  const away = useSharedValue(1);
  const dragged = useSharedValue(0);

  useEffect(() => {
    if (open) {
      setMounted(true);
      dragged.value = 0;
      away.value = withTiming(0, { duration: MOVE_MS });
      return;
    }
    away.value = withTiming(1, { duration: MOVE_MS }, (finished) => {
      if (finished === true) {
        runOnJS(setMounted)(false);
      }
    });
  }, [open, away, dragged]);

  const drag = Gesture.Pan()
    .onUpdate(({ translationY }) => {
      dragged.value = Math.max(0, translationY);
    })
    .onEnd(({ translationY, velocityY }) => {
      if (translationY > CLOSE_AFTER || velocityY > CLOSE_SPEED) {
        runOnJS(onClose)();
        return;
      }
      dragged.value = withTiming(0, { duration: MOVE_MS });
    });

  const panel = useAnimatedStyle(() => ({ transform: [{ translateY: away.value * height + dragged.value }] }));
  const shade = useAnimatedStyle(() => ({ opacity: 1 - away.value }));

  if (!mounted) {
    return null;
  }
  return (
    <Modal transparent statusBarTranslucent navigationBarTranslucent visible animationType="none" onRequestClose={onClose}>
      <GestureHandlerRootView style={styles.fill}>
        <Animated.View style={[StyleSheet.absoluteFill, styles.scrim, shade]}>
          <Pressable accessibilityRole="button" accessibilityLabel="Close" style={styles.fill} onPress={onClose} />
        </Animated.View>
        <KeyboardAvoidingView behavior="padding" pointerEvents="box-none" style={styles.bottom}>
          <Animated.View accessibilityViewIsModal style={[styles.panel, { maxHeight: height * 0.86, paddingBottom: bottom + space.lg }, panel]}>
            <GestureDetector gesture={drag}>
              <View style={styles.head}>
                <View style={styles.grip} />
                <Text kind="title" numberOfLines={2} accessibilityRole="header">
                  {title}
                </Text>
                {line === undefined ? null : (
                  <Text kind="small" tone="dim">
                    {line}
                  </Text>
                )}
              </View>
            </GestureDetector>
            <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={styles.content}>
              {children}
            </ScrollView>
          </Animated.View>
        </KeyboardAvoidingView>
      </GestureHandlerRootView>
    </Modal>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    fill: { flex: 1 },
    scrim: { backgroundColor: color.scrim },
    bottom: { flex: 1, justifyContent: 'flex-end' },
    panel: { borderTopLeftRadius: radius.lg, borderTopRightRadius: radius.lg, backgroundColor: color.sheet },
    head: { paddingHorizontal: space.lg, paddingTop: space.sm, paddingBottom: space.md, gap: space.xs },
    grip: { alignSelf: 'center', width: 36, height: 4, marginBottom: space.md, borderRadius: radius.pill, backgroundColor: color.line },
    content: { paddingHorizontal: space.sm },
  }),
);
