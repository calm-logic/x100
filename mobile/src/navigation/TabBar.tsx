import type { BottomTabBarProps } from '@react-navigation/bottom-tabs';
import { CircleAlert, MessagesSquare, Settings, type LucideIcon } from 'lucide-react-native';
import { StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { useLinks } from '../link/context';
import { everyProject } from '../link/merged';
import { waitingCount } from '../project/list';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Count } from '../ui/Count';
import { Icon } from '../ui/Icon';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';

const ICONS: Record<string, LucideIcon> = { Projects: MessagesSquare, Waiting: CircleAlert, Settings };

export function TabBar({ state, navigation }: BottomTabBarProps) {
  const styles = useStyles();
  const { bottom } = useSafeAreaInsets();
  const waiting = waitingCount(everyProject(useLinks().all));
  return (
    <View style={[styles.bar, { paddingBottom: Math.max(bottom, space.sm) }]}>
      {state.routes.map(({ key, name }, index) => {
        const here = index === state.index;
        const count = name === 'Waiting' ? waiting : 0;
        return (
          <Tap key={key} label={count > 0 ? `${name}, ${count}` : name} role="tab" selected={here} onPress={() => navigation.navigate(name)} style={styles.tab}>
            <Icon of={ICONS[name]} size={22} tone={here ? 'text' : 'dim'} />
            <Text kind="small" tone={here ? 'text' : 'dim'} style={styles.label}>
              {name}
            </Text>
            {count === 0 ? null : (
              <View style={styles.count}>
                <Count count={count} label={`${count} waiting on you`} />
              </View>
            )}
          </Tap>
        );
      })}
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    bar: { flexDirection: 'row', paddingTop: space.xs, paddingHorizontal: space.sm, backgroundColor: color.bg, borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: color.line },
    tab: { flex: 1, alignItems: 'center', justifyContent: 'center', gap: 2, minHeight: 50, borderRadius: radius.md },
    label: { fontSize: 12, lineHeight: 15 },
    count: { position: 'absolute', top: 2, left: '50%', marginLeft: 8 },
  }),
);
