import { StyleSheet, View } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { radius } from '../theme/tokens';
import { Text } from './Text';

export function Count({ count, label }: { count: number; label: string }) {
  const styles = useStyles();
  return (
    <View accessible accessibilityLabel={label} style={styles.count}>
      <Text kind="smallStrong" style={styles.number}>
        {count > 99 ? '99+' : count}
      </Text>
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    count: { minWidth: 20, height: 20, paddingHorizontal: 6, borderRadius: radius.pill, alignItems: 'center', justifyContent: 'center', backgroundColor: color.ask },
    number: { color: color.bg, fontSize: 12, lineHeight: 16 },
  }),
);
