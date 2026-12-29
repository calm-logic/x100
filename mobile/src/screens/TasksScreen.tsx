import { MessageSquare } from 'lucide-react-native';
import { useMemo, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { age } from '../format/clock';
import { taskLabel } from '../format/values';
import type { TaskRow } from '../gateway/protocol';
import { useProject } from '../link/LinkProvider';
import type { ScreenProps } from '../navigation/routes';
import { LoadedList } from '../project/LoadedList';
import { useTasks } from '../project/reads';
import { filtersOf, placedTasks, statusDot, type Filter } from '../project/tasks';
import { space } from '../theme/tokens';
import { Dot } from '../ui/Dot';
import { Header } from '../ui/Header';
import { Icon } from '../ui/Icon';
import { Pills } from '../ui/Pills';
import { Row } from '../ui/Row';
import { Screen } from '../ui/Screen';
import { SearchField } from '../ui/SearchField';
import { Text } from '../ui/Text';
import { useNow } from '../ui/useNow';
import { ConnectionLine } from './ConnectionLine';

function TaskLine({ task, depth, now, onOpen }: { task: TaskRow; depth: number; now: number; onOpen: () => void }) {
  const over = task.status === 'done' || task.status === 'cancelled';
  return (
    <Row
      title={task.title}
      label={`${taskLabel(task.number)}, ${task.title}, ${task.state}`}
      titleLines={2}
      quiet={over}
      indent={depth}
      time={age(task.done ?? task.opened, now)}
      lead={<Dot {...statusDot(task)} />}
      line={
        <View style={styles.line}>
          <Text kind="small" tone="dim">
            {taskLabel(task.number)}
          </Text>
          <Text kind="small" tone={task.needs_you > 0 ? 'ask' : 'dim'} numberOfLines={1} style={styles.shrink}>
            {task.state}
          </Text>
          {task.assignee_name === null || over ? null : (
            <Text kind="small" tone="dim" numberOfLines={1} style={styles.shrink}>
              {task.assignee_name}
            </Text>
          )}
        </View>
      }
      end={
        <View style={styles.marks}>
          {task.priority === 'urgent' && !over ? (
            <Text kind="smallStrong" tone="ask">
              Urgent
            </Text>
          ) : null}
          {task.comments === 0 ? null : (
            <View style={styles.comments}>
              <Icon of={MessageSquare} size={13} tone="dim" />
              <Text kind="small" tone="dim">
                {task.comments}
              </Text>
            </View>
          )}
        </View>
      }
      onPress={onOpen}
    />
  );
}

export function TasksScreen({ route, navigation }: ScreenProps<'Tasks'>) {
  const { project } = route.params;
  const name = useProject(project)?.name;
  const now = useNow(60_000);
  const { value, problem, refreshing, reload } = useTasks(project);
  const [filter, setFilter] = useState<Filter>('all');
  const [query, setQuery] = useState('');
  const rows = useMemo(() => (value === null ? null : placedTasks(value, filter, query)), [value, filter, query]);
  return (
    <Screen>
      <Header title="Tasks" line={name} onBack={() => navigation.goBack()} />
      <ConnectionLine />
      <SearchField value={query} placeholder="Search tasks" onChange={setQuery} />
      {value === null || value.length === 0 ? null : <Pills pills={filtersOf(value)} chosen={filter} onChoose={setFilter} />}
      <LoadedList
        rows={rows}
        problem={problem}
        refreshing={refreshing}
        onRefresh={reload}
        keyOf={({ task }) => task.task}
        render={({ task, depth }) => <TaskLine task={task} depth={depth} now={now} onOpen={() => navigation.navigate('Task', { project, task: task.task })} />}
        empty={value !== null && value.length > 0 ? 'No task matches.' : 'No tasks yet.'}
      />
    </Screen>
  );
}

const styles = StyleSheet.create({
  line: { flexDirection: 'row', gap: space.sm },
  shrink: { flexShrink: 1 },
  marks: { flexDirection: 'row', alignItems: 'center', gap: space.md },
  comments: { flexDirection: 'row', alignItems: 'center', gap: space.xs },
});
