import { ChevronDown, ChevronLeft, type LucideIcon } from 'lucide-react-native';
import type { ReactNode } from 'react';
import { StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Icon } from './Icon';
import { Tap } from './Tap';
import { Text } from './Text';

const ROUND = 44;

export function RoundButton({ label, icon, onPress, disabled }: { label: string; icon: LucideIcon; onPress: () => void; disabled?: boolean }) {
  const styles = useStyles();
  return (
    <Tap label={label} onPress={onPress} disabled={disabled} hitSlop={4} style={styles.round}>
      <Icon of={icon} />
    </Tap>
  );
}

export type PillButton = { label: string; icon: LucideIcon; onPress: () => void };

export function ButtonPill({ buttons }: { buttons: PillButton[] }) {
  const styles = useStyles();
  return (
    <View style={styles.pill}>
      {buttons.map(({ label, icon, onPress }) => (
        <Tap key={label} label={label} onPress={onPress} style={styles.inPill}>
          <Icon of={icon} />
        </Tap>
      ))}
    </View>
  );
}

type Props = { title: string; line?: ReactNode; onBack?: () => void; onTitle?: () => void; titleLabel?: string; children?: ReactNode };

export function Header({ title, line, onBack, onTitle, titleLabel, children }: Props) {
  const styles = useStyles();
  const { top } = useSafeAreaInsets();
  const words = (
    <>
      <View style={styles.titleRow}>
        <Text kind="title" numberOfLines={1} style={styles.shrink} accessibilityRole="header">
          {title}
        </Text>
        {onTitle === undefined ? null : <Icon of={ChevronDown} size={16} tone="dim" />}
      </View>
      {typeof line === 'string' ? (
        <Text kind="small" tone="dim" numberOfLines={1}>
          {line}
        </Text>
      ) : (
        line
      )}
    </>
  );
  return (
    <View style={[styles.header, { paddingTop: top + space.sm }]}>
      {onBack === undefined ? null : <RoundButton label="Back" icon={ChevronLeft} onPress={onBack} />}
      {onTitle === undefined ? (
        <View style={styles.title}>{words}</View>
      ) : (
        <Tap label={titleLabel ?? title} onPress={onTitle} style={styles.title}>
          {words}
        </Tap>
      )}
      {children}
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    header: { flexDirection: 'row', alignItems: 'center', gap: space.md, paddingHorizontal: space.md, paddingBottom: space.sm },
    round: { width: ROUND, height: ROUND, borderRadius: radius.pill, alignItems: 'center', justifyContent: 'center', backgroundColor: color.raised },
    pill: { flexDirection: 'row', height: ROUND, paddingHorizontal: space.xs, borderRadius: radius.pill, backgroundColor: color.raised },
    inPill: { width: ROUND, height: ROUND, borderRadius: radius.pill, alignItems: 'center', justifyContent: 'center' },
    title: { flex: 1, minHeight: ROUND, justifyContent: 'center', borderRadius: radius.sm },
    titleRow: { flexDirection: 'row', alignItems: 'center', gap: space.xs },
    shrink: { flexShrink: 1 },
  }),
);
