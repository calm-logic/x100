import { SquarePen, Plus } from 'lucide-react-native';
import { useMemo, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { age } from '../format/clock';
import type { Project } from '../gateway/protocol';
import { InProject, useLinks } from '../link/context';
import { everyProject, type PlacedProject } from '../link/merged';
import { plain } from '../markdown/plain';
import { useGo } from '../navigation/routes';
import { sortedProjects } from '../project/list';
import { LoadedList } from '../project/LoadedList';
import { useDo } from '../project/useDo';
import { withoutMark } from '../thread/blocks';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Choice } from '../ui/Choice';
import { Count } from '../ui/Count';
import { Header, RoundButton } from '../ui/Header';
import { Icon } from '../ui/Icon';
import { Row } from '../ui/Row';
import { Screen } from '../ui/Screen';
import { SearchField } from '../ui/SearchField';
import { Sheet } from '../ui/Sheet';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { useNow } from '../ui/useNow';
import { AnyConnectionLine } from './ConnectionLine';

function preview({ last }: Project): string {
  if (last === undefined) {
    return 'No messages yet';
  }
  const text = last.text === '' ? 'Attachment' : plain(last.by_builder ? withoutMark(last.text) : last.text);
  return last.by_builder ? `You: ${text}` : text;
}

function ProjectRow({ project, now, onOpen, onHold }: { project: PlacedProject; now: number; onOpen: () => void; onHold: () => void }) {
  const styles = useStyles();
  const waiting = project.waiting ?? 0;
  const state = project.away ? 'Offline' : project.paused === true ? 'Paused' : project.live ? 'Working' : null;
  return (
    <Row
      title={project.name}
      label={[project.name, project.computer, state, waiting > 0 ? `${waiting} waiting on you` : null].filter(Boolean).join(', ')}
      time={project.last === undefined ? null : age(project.last.at, now)}
      line={
        project.computer === null ? (
          preview(project)
        ) : (
          <View>
            <Text kind="small" tone="muted" numberOfLines={1}>
              {preview(project)}
            </Text>
            <Text kind="small" tone="dim" numberOfLines={1}>
              {project.computer}
            </Text>
          </View>
        )
      }
      end={
        <View style={styles.state}>
          {state === null ? null : (
            <>
              {state === 'Working' ? <Spinner size={11} tone="muted" /> : null}
              <Text kind="small" tone="muted">
                {state}
              </Text>
            </>
          )}
          {waiting === 0 ? null : <Count count={waiting} label={`${waiting} waiting on you`} />}
        </View>
      }
      onPress={onOpen}
      onLongPress={onHold}
    />
  );
}

function PauseChoice({ project: { project, paused }, pick }: { project: Project; pick: (act: () => void) => void }) {
  const { run } = useDo();
  return paused === true ? (
    <Choice title="Resume" onPress={() => pick(() => void run('projects.resume', { project }, 'Resumed'))} />
  ) : (
    <Choice title="Pause" onPress={() => pick(() => void run('projects.pause', { project }, 'Paused'))} />
  );
}

export function ProjectsScreen() {
  const styles = useStyles();
  const go = useGo();
  const now = useNow(30_000);
  const { all, several } = useLinks();
  const [query, setQuery] = useState('');
  const [archived, setArchived] = useState(false);
  const [starting, setStarting] = useState(false);
  const [held, setHeld] = useState<PlacedProject | null>(null);
  const [holding, setHolding] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const projects = useMemo(() => everyProject(all), [all]);
  const fixture = all.some(({ snapshot }) => snapshot.fixture);
  const rows = useMemo(() => (projects === null ? null : sortedProjects(projects, query, archived)), [projects, query, archived]);
  const stored = (projects ?? []).filter((project) => project.archived).length;

  function pull() {
    setRefreshing(true);
    void Promise.all(all.map((link) => link.wake())).finally(() => setRefreshing(false));
  }

  function pick(open: () => void) {
    setStarting(false);
    setHolding(false);
    open();
  }

  return (
    <Screen>
      <Header title={archived ? 'Archived' : 'Projects'} line={fixture ? 'Fixture: stand-in gateway' : several ? undefined : all[0].computer.name} onBack={archived ? () => setArchived(false) : undefined}>
        <RoundButton label="New project" icon={Plus} onPress={() => go.navigate('NewProject')} />
      </Header>
      <AnyConnectionLine />
      <View style={styles.search}>
        <SearchField value={query} placeholder="Search projects" onChange={setQuery} />
      </View>
      <LoadedList
        rows={rows}
        problem={null}
        refreshing={refreshing}
        onRefresh={pull}
        keyOf={(project) => project.project}
        render={(project) => (
          <ProjectRow
            project={project}
            now={now}
            onOpen={() => go.navigate('Chat', { project: project.project })}
            onHold={() => {
              setHeld(project);
              setHolding(true);
            }}
          />
        )}
        empty={query === '' ? 'No projects yet.' : 'No project matches.'}
        room={72}
        foot={
          archived || stored === 0 || query !== '' ? undefined : (
            <Tap label={`Archived, ${stored}`} onPress={() => setArchived(true)} style={styles.archived}>
              <Text kind="small" tone="dim">
                {`${stored} archived`}
              </Text>
            </Tap>
          )
        }
      />
      {projects === null || archived ? null : (
        <Tap label="New message" onPress={() => setStarting(true)} style={styles.compose}>
          <Icon of={SquarePen} size={22} tone="onPrimary" />
        </Tap>
      )}
      <Sheet open={starting} title="New message" onClose={() => setStarting(false)}>
        {sortedProjects(projects ?? [], '', false).map((project) => (
          <Choice key={project.project} title={project.name} line={project.computer ?? undefined} onPress={() => pick(() => go.navigate('Chat', { project: project.project, target: project.last === undefined ? 'primary' : 'new' }))} />
        ))}
        <Choice title="New project" icon={Plus} onPress={() => pick(() => go.navigate('NewProject'))} />
      </Sheet>
      <Sheet open={holding} title={held?.name ?? ''} onClose={() => setHolding(false)}>
        {held === null ? null : (
          <>
            <Choice title="New conversation" onPress={() => pick(() => go.navigate('Chat', { project: held.project, target: 'new' }))} />
            <Choice title="Tasks" onPress={() => pick(() => go.navigate('Tasks', { project: held.project }))} />
            <Choice title="Agents" onPress={() => pick(() => go.navigate('Agents', { project: held.project }))} />
            <InProject project={held.project}>
              <PauseChoice project={held} pick={pick} />
            </InProject>
          </>
        )}
      </Sheet>
    </Screen>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    search: { paddingVertical: space.xs },
    state: { flexDirection: 'row', alignItems: 'center', gap: 6 },
    archived: { minHeight: 48, alignItems: 'center', justifyContent: 'center' },
    compose: {
      position: 'absolute',
      right: space.lg,
      bottom: space.lg,
      width: 56,
      height: 56,
      alignItems: 'center',
      justifyContent: 'center',
      borderRadius: radius.pill,
      backgroundColor: color.primary,
      elevation: 4,
    },
  }),
);
