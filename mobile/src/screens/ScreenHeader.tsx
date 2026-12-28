import { Pressable, StyleSheet, Text, View } from 'react-native';
import { color, space, touchTarget, type } from '../theme/tokens';

type Props = { title: string; line?: string; backLabel: string; onBack: () => void };

export function ScreenHeader({ title, line, backLabel, onBack }: Props) {
  return (
    <View style={styles.header}>
      <Pressable accessibilityRole="button" accessibilityLabel={backLabel} onPress={onBack} style={styles.back}>
        <Text style={styles.backText}>‹</Text>
      </Pressable>
      <View style={styles.title}>
        <Text style={[type.strong, styles.ink]} numberOfLines={1}>
          {title}
        </Text>
        {line === undefined ? null : <Text style={styles.small}>{line}</Text>}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  header: { flexDirection: 'row', alignItems: 'center', gap: space.xs, paddingRight: space.md, paddingVertical: space.xs },
  back: { width: touchTarget, height: touchTarget, alignItems: 'center', justifyContent: 'center' },
  backText: { fontSize: 32, lineHeight: 36, color: color.ink },
  title: { flex: 1 },
  ink: { color: color.ink },
  small: { ...type.small, color: color.muted },
});
