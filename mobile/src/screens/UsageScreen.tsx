import { useState } from 'react';
import { ScrollView, StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { compact, counted } from '../format/values';
import { callMethod } from '../gateway/methods';
import type { ToolRow } from '../gateway/protocol';
import { useProject } from '../link/LinkProvider';
import type { ScreenProps } from '../navigation/routes';
import { useLoaded } from '../project/useLoaded';
import { space } from '../theme/tokens';
import { shortName } from '../thread/calls';
import { Header } from '../ui/Header';
import { Empty, Problem } from '../ui/Notice';
import { Pills } from '../ui/Pills';
import { Screen } from '../ui/Screen';
import { RowSkeleton } from '../ui/Skeleton';
import { Text } from '../ui/Text';
import { ConnectionLine } from './ConnectionLine';

type By = 'tool' | 'program';
const BY = [
  { key: 'tool' as const, label: 'Tools' },
  { key: 'program' as const, label: 'Shell programs' },
];

function UsageRow({ row }: { row: ToolRow }) {
  return (
    <View style={styles.row} accessible>
      <View style={styles.words}>
        <Text kind="row" numberOfLines={1}>
          {shortName(row.name)}
        </Text>
        <Text kind="small" tone="dim">
          {counted(row.calls, 'call')}
        </Text>
      </View>
      <Text kind="row" tone="muted" style={styles.number}>
        {compact(row.carried_tokens)}
      </Text>
    </View>
  );
}

export function UsageScreen({ route, navigation }: ScreenProps<'Usage'>) {
  const { project } = route.params;
  const { bottom } = useSafeAreaInsets();
  const name = useProject(project)?.name;
  const { value, problem, reload } = useLoaded(`usage/${project}`, (client) => callMethod(client, 'usage.tools', { project }));
  const [by, setBy] = useState<By>('tool');
  const rows = [...((by === 'tool' ? value?.by_tool : value?.by_program) ?? [])].sort((a, b) => b.carried_tokens - a.carried_tokens);
  return (
    <Screen>
      <Header title="Usage" line={name} onBack={() => navigation.goBack()} />
      <ConnectionLine />
      {value === null ? (
        problem === null ? (
          <RowSkeleton />
        ) : (
          <Problem text={problem} onRetry={reload} />
        )
      ) : (
        <ScrollView contentContainerStyle={{ flexGrow: 1, paddingBottom: bottom + space.xl }}>
          <View style={styles.total}>
            <Text kind="heading">{compact(value.input_tokens)}</Text>
            <Text kind="small" tone="dim">
              Input tokens
            </Text>
          </View>
          {value.total.calls === 0 ? (
            <Empty text="No tool calls yet." />
          ) : (
            <>
              <Pills pills={BY} chosen={by} onChoose={setBy} />
              <View style={styles.columns}>
                <Text kind="small" tone="dim">
                  Tokens carried by results
                </Text>
              </View>
              {rows.map((row) => (
                <UsageRow key={row.name} row={row} />
              ))}
            </>
          )}
        </ScrollView>
      )}
    </Screen>
  );
}

const styles = StyleSheet.create({
  total: { paddingHorizontal: space.lg, paddingVertical: space.md },
  columns: { alignItems: 'flex-end', paddingHorizontal: space.lg, paddingTop: space.sm },
  row: { flexDirection: 'row', alignItems: 'center', gap: space.md, minHeight: 56, paddingHorizontal: space.lg },
  words: { flex: 1 },
  number: { fontVariant: ['tabular-nums'] },
});
