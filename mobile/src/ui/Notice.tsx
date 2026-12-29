import { StyleSheet, View } from 'react-native';
import { space } from '../theme/tokens';
import { Button } from './Button';
import { Text } from './Text';

export function Empty({ text }: { text: string }) {
  return (
    <View style={styles.middle}>
      <Text tone="dim" style={styles.words}>
        {text}
      </Text>
    </View>
  );
}

export function Problem({ text, onRetry }: { text: string; onRetry?: () => void }) {
  return (
    <View style={styles.middle}>
      <Text tone="muted" style={styles.words}>
        {text}
      </Text>
      {onRetry === undefined ? null : <Button label="Load again" onPress={onRetry} />}
    </View>
  );
}

const styles = StyleSheet.create({
  middle: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: space.lg, padding: space.xl, minHeight: 200 },
  words: { textAlign: 'center' },
});
