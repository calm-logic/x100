import { StyleSheet } from 'react-native';
import type { LucideIcon } from 'lucide-react-native';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Icon } from './Icon';
import { Spinner } from './Spinner';
import { Tap } from './Tap';
import { Text, type Tone } from './Text';

type Look = 'filled' | 'quiet' | 'danger';
type Props = { label: string; look?: Look; icon?: LucideIcon; busy?: boolean; disabled?: boolean; onPress: () => void };

const TONES: Record<Look, Tone> = { filled: 'onPrimary', quiet: 'text', danger: 'error' };

export function Button({ label, look = 'quiet', icon, busy = false, disabled = false, onPress }: Props) {
  const styles = useStyles();
  const tone = TONES[look];
  return (
    <Tap label={label} onPress={onPress} disabled={disabled || busy} style={[styles.button, look === 'filled' ? styles.filled : styles.quiet]}>
      {busy ? <Spinner size={16} tone={tone} /> : icon === undefined ? null : <Icon of={icon} size={18} tone={tone} />}
      <Text kind="row" tone={tone}>
        {label}
      </Text>
    </Tap>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    button: {
      flexDirection: 'row',
      alignItems: 'center',
      justifyContent: 'center',
      gap: space.sm,
      minHeight: touchTarget,
      paddingHorizontal: space.lg,
      borderRadius: radius.pill,
    },
    filled: { backgroundColor: color.primary },
    quiet: { backgroundColor: color.raised },
  }),
);
