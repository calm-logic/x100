import { StyleSheet, View } from 'react-native';
import { space } from '../theme/tokens';
import { Text } from './Text';

export function LineCounts({ added, removed }: { added: number; removed: number }) {
  if (added === 0 && removed === 0) {
    return null;
  }
  return (
    <View style={styles.counts} accessible accessibilityLabel={`${added} added, ${removed} removed`}>
      {added === 0 ? null : <Text kind="small" tone="live">{`+${added}`}</Text>}
      {removed === 0 ? null : <Text kind="small" tone="error">{`-${removed}`}</Text>}
    </View>
  );
}

const styles = StyleSheet.create({ counts: { flexDirection: 'row', gap: space.xs + 2 } });
