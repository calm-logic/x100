import { ScrollView, StyleSheet } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Tap } from './Tap';
import { Text } from './Text';

export type Pill<T extends string> = { key: T; label: string; count?: number };

type Props<T extends string> = { pills: Pill<T>[]; chosen: T; onChoose: (key: T) => void };

export function Pills<T extends string>({ pills, chosen, onChoose }: Props<T>) {
  const styles = useStyles();
  return (
    <ScrollView horizontal showsHorizontalScrollIndicator={false} style={styles.strip} contentContainerStyle={styles.inside} keyboardShouldPersistTaps="handled">
      {pills.map(({ key, label, count }) => (
        <Tap key={key} label={label} role="tab" selected={key === chosen} hitSlop={6} onPress={() => onChoose(key)} style={[styles.pill, key === chosen && styles.chosen]}>
          <Text kind="smallStrong" tone={key === chosen ? 'onPrimary' : 'muted'}>
            {label}
          </Text>
          {count === undefined ? null : (
            <Text kind="small" tone={key === chosen ? 'onPrimary' : 'dim'}>
              {count}
            </Text>
          )}
        </Tap>
      ))}
    </ScrollView>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    strip: { flexGrow: 0 },
    inside: { gap: space.sm, paddingHorizontal: space.lg, paddingVertical: space.sm },
    pill: { flexDirection: 'row', alignItems: 'center', gap: 6, height: 34, paddingHorizontal: 14, borderRadius: radius.pill, backgroundColor: color.raised },
    chosen: { backgroundColor: color.primary },
  }),
);
