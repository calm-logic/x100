import type { ReactNode } from 'react';
import { Pressable, type AccessibilityRole, type StyleProp, type ViewStyle } from 'react-native';
import { useTheme } from '../theme/ThemeProvider';
import { useHaptics } from './haptics';

export type TapProps = {
  label: string;
  onPress: () => void;
  onLongPress?: () => void;
  disabled?: boolean;
  selected?: boolean;
  expanded?: boolean;
  checked?: boolean;
  role?: AccessibilityRole;
  style?: StyleProp<ViewStyle>;
  hitSlop?: number;
  children: ReactNode;
};

export function Tap({ label, onPress, onLongPress, disabled = false, selected, expanded, checked, role = 'button', style, hitSlop, children }: TapProps) {
  const { color } = useTheme();
  const haptics = useHaptics();
  const held = () => {
    haptics.hold();
    onLongPress?.();
  };
  return (
    <Pressable
      accessibilityRole={role}
      accessibilityLabel={label}
      accessibilityState={{ disabled, selected, expanded, checked }}
      disabled={disabled}
      hitSlop={hitSlop}
      onPress={() => {
        haptics.tap();
        onPress();
      }}
      onLongPress={onLongPress === undefined ? undefined : held}
      style={({ pressed }) => [style, pressed && { backgroundColor: color.pressed }, disabled && { opacity: 0.45 }]}
    >
      {children}
    </Pressable>
  );
}
