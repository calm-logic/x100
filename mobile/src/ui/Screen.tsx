import type { ReactNode } from 'react';
import { StyleSheet, View } from 'react-native';
import { themed } from '../theme/ThemeProvider';

export function Screen({ children }: { children: ReactNode }) {
  const styles = useStyles();
  return <View style={styles.screen}>{children}</View>;
}

const useStyles = themed(({ color }) => StyleSheet.create({ screen: { flex: 1, backgroundColor: color.bg } }));
