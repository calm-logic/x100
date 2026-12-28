import { useMemo, useState } from 'react';
import { ScrollView } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { callMethod } from '../gateway/methods';
import { useProject } from '../link/LinkProvider';
import { Markdown } from '../markdown/Markdown';
import type { ScreenProps } from '../navigation/routes';
import { LoadedList } from '../project/LoadedList';
import { useTasks } from '../project/reads';
import { useLoaded } from '../project/useLoaded';
import { space } from '../theme/tokens';
import { Header } from '../ui/Header';
import { Problem } from '../ui/Notice';
import { Row } from '../ui/Row';
import { Screen } from '../ui/Screen';
import { SearchField } from '../ui/SearchField';
import { ChatSkeleton } from '../ui/Skeleton';
import { ConnectionLine } from './ConnectionLine';

function fileName(path: string): string {
  return path.split('/').at(-1) ?? path;
}

export function SpecsScreen({ route, navigation }: ScreenProps<'Specs'>) {
  const { project } = route.params;
  const name = useProject(project)?.name;
  const { value, problem, refreshing, reload } = useLoaded(`specs/${project}`, (client) => callMethod(client, 'specs.list', { project }));
  const [query, setQuery] = useState('');
  const rows = useMemo(() => {
    const wanted = query.trim().toLowerCase();
    return value?.files.filter(({ path, headings }) => [path, ...headings.map((heading) => heading.text)].some((text) => text.toLowerCase().includes(wanted))) ?? null;
  }, [value, query]);
  return (
    <Screen>
      <Header title="Specs" line={name} onBack={() => navigation.goBack()} />
      <ConnectionLine />
      {value === null || value.files.length === 0 ? null : <SearchField value={query} placeholder="Search specs" onChange={setQuery} />}
      <LoadedList
        rows={rows}
        problem={problem}
        refreshing={refreshing}
        onRefresh={reload}
        keyOf={(file) => file.path}
        render={({ path, headings }) => (
          <Row title={headings[0]?.text ?? fileName(path)} line={path} chevron onPress={() => navigation.navigate('Spec', { project, path })} />
        )}
        empty={query === '' ? 'No specs yet.' : 'No spec matches.'}
      />
    </Screen>
  );
}

export function SpecScreen({ route, navigation }: ScreenProps<'Spec'>) {
  const { project, path } = route.params;
  const { bottom } = useSafeAreaInsets();
  const tasks = useTasks(project, false).value;
  const { value, problem, reload } = useLoaded(`spec/${project}/${path}`, (client) => callMethod(client, 'specs.read', { project, path }));
  const onTask = useMemo(
    () => (number: number) => {
      const task = tasks?.find((row) => row.number === number);
      if (task !== undefined) {
        navigation.navigate('Task', { project, task: task.task });
      }
    },
    [tasks, navigation, project],
  );
  return (
    <Screen>
      <Header title={fileName(path)} onBack={() => navigation.goBack()} />
      <ConnectionLine />
      {value !== null ? (
        <ScrollView contentContainerStyle={{ padding: space.lg, paddingBottom: bottom + space.xl }}>
          <Markdown text={value.text} onTask={onTask} />
        </ScrollView>
      ) : problem !== null ? (
        <Problem text={problem} onRetry={reload} />
      ) : (
        <ChatSkeleton />
      )}
    </Screen>
  );
}
