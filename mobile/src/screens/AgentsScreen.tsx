import { useMemo, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { age } from '../format/clock';
import { capital, taskLabel } from '../format/values';
import type { RunRow } from '../gateway/protocol';
import { useProject } from '../link/LinkProvider';
import type { ScreenProps } from '../navigation/routes';
import { LoadedList } from '../project/LoadedList';
import { useRuns, useTasks } from '../project/reads';
import { isOver, isWorking, phaseLabel, sortedRuns } from '../project/tasks';
import { space } from '../theme/tokens';
import { Dot } from '../ui/Dot';
import { Header } from '../ui/Header';
import { ProviderLogo } from '../ui/ProviderLogo';
import { Row } from '../ui/Row';
import { Screen } from '../ui/Screen';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { useNow } from '../ui/useNow';
import { ConnectionLine } from './ConnectionLine';

function AgentRow({ row, task, now, onOpen }: { row: RunRow; task: number | undefined; now: number; onOpen: () => void }) {
  const over = isOver(row);
  return (
    <Row
      title={row.title === '' ? row.name : row.title}
      label={`${row.name}, ${phaseLabel(row)}`}
      quiet={over}
      time={age(row.active, now)}
      lead={isWorking(row) ? <Spinner size={13} /> : <Dot tone={row.phase === 'failed' ? 'error' : 'dim'} hollow={!over} />}
      line={
        <View style={styles.line}>
          <Text kind="small" tone="dim" numberOfLines={1} style={styles.shrink}>
            {row.title === '' ? capital(row.run.purpose) : row.name}
          </Text>
          {task === undefined ? null : (
            <Text kind="small" tone="dim">
              {taskLabel(task)}
            </Text>
          )}
        </View>
      }
      end={
        row.lease === null ? undefined : (
          <View style={styles.model}>
            <ProviderLogo model={row.lease.model} size={13} />
            <Text kind="small" tone="dim">
              {capital(row.lease.effort)}
            </Text>
          </View>
        )
      }
      onPress={onOpen}
    />
  );
}

export function AgentsScreen({ route, navigation }: ScreenProps<'Agents'>) {
  const { project } = route.params;
  const name = useProject(project)?.name;
  const now = useNow(30_000);
  const { value, problem, refreshing, reload } = useRuns(project);
  const tasks = useTasks(project, false).value;
  const [ended, setEnded] = useState(false);
  const numbers = useMemo(() => new Map((tasks ?? []).map((task) => [task.task, task.number])), [tasks]);
  const sorted = useMemo(() => (value === null ? null : sortedRuns(value)), [value]);
  const over = (sorted ?? []).filter(isOver).length;
  const rows = sorted === null || ended ? sorted : sorted.filter((row) => !isOver(row));
  return (
    <Screen>
      <Header title="Agents" line={name} onBack={() => navigation.goBack()} />
      <ConnectionLine />
      <LoadedList
        rows={rows}
        problem={problem}
        refreshing={refreshing}
        onRefresh={reload}
        keyOf={(row) => row.run.id}
        render={(row) => (
          <AgentRow
            row={row}
            task={row.run.task === undefined ? undefined : numbers.get(row.run.task)}
            now={now}
            onOpen={() => navigation.navigate('Thread', { project, thread: { agent: row.run.agent, run: row.run.id }, title: row.name })}
          />
        )}
        empty="No agent is running."
        foot={
          over === 0 ? undefined : (
            <Tap label={ended ? 'Hide finished' : `Show ${over} finished`} expanded={ended} onPress={() => setEnded(!ended)} style={styles.more}>
              <Text kind="small" tone="muted">
                {ended ? 'Hide finished' : `Show ${over} finished`}
              </Text>
            </Tap>
          )
        }
      />
    </Screen>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: 'row', gap: space.sm },
  shrink: { flexShrink: 1 },
  model: { flexDirection: 'row', alignItems: 'center', gap: 6 },
  more: { minHeight: 48, alignItems: 'center', justifyContent: 'center' },
});
