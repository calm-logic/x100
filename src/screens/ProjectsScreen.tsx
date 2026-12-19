import { StyleSheet, Text, View } from 'react-native';
import { color, space, type } from '../theme/tokens';

export function ProjectsScreen({ daemonName }: { daemonName: string }) {
  return (
    <View style={styles.body}>
      <Text style={[styles.heading, type.heading]}>Projects</Text>
      <Text style={styles.muted}>Paired with {daemonName}.</Text>
    </View>
  );
}

const styles = StyleSheet.create({
  body: { flex: 1, padding: space.lg, gap: space.sm, backgroundColor: color.bg },
  heading: { color: color.ink },
  muted: { ...type.body, color: color.muted },
});
