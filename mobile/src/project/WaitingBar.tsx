import { ChevronRight } from 'lucide-react-native';
import { StyleSheet, View } from 'react-native';
import { useGo } from '../navigation/routes';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Dot } from '../ui/Dot';
import { Icon } from '../ui/Icon';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { useWaiting } from './reads';

export function WaitingBar({ project }: { project: string }) {
  const styles = useStyles();
  const go = useGo();
  const waits = (useWaiting().value ?? []).filter((entry) => entry.project === project && entry.kind !== 'question');
  const [first] = waits;
  if (first === undefined) {
    return null;
  }
  const only = waits.length === 1;
  const open = () => (only ? go.navigate('WaitingEntry', { id: first.id }) : go.navigate('Tabs', { screen: 'Waiting' }));
  return (
    <Tap label={only ? first.label : `${waits.length} waiting on you`} onPress={open} style={styles.bar}>
      <Dot tone="ask" />
      <View style={styles.words}>
        <Text kind="row" numberOfLines={1}>
          {only ? first.label : `${waits.length} waiting on you`}
        </Text>
        {only ? (
          <Text kind="small" tone="dim" numberOfLines={1}>
            {first.title}
          </Text>
        ) : null}
      </View>
      <Icon of={ChevronRight} size={18} tone="dim" />
    </Tap>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    bar: {
      flexDirection: 'row',
      alignItems: 'center',
      gap: space.md,
      minHeight: touchTarget,
      marginHorizontal: space.md,
      marginBottom: space.xs,
      paddingHorizontal: space.lg,
      paddingVertical: space.sm,
      borderRadius: radius.lg,
      backgroundColor: color.raised,
    },
    words: { flex: 1 },
  }),
);
