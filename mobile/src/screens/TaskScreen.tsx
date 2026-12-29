import { ChevronRight, Ellipsis, FileDiff } from 'lucide-react-native';
import { useMemo, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { Composer } from '../chat/Composer';
import { taskLabel } from '../format/values';
import type { Priority, TaskEdit, TaskRow } from '../gateway/protocol';
import { useLink } from '../link/LinkProvider';
import type { ScreenProps } from '../navigation/routes';
import { useRuns, useTasks } from '../project/reads';
import { isOver, isWorking, latestRunOf, phaseLabel, statusDot } from '../project/tasks';
import { useDo } from '../project/useDo';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { blocksOfThread } from '../thread/blocks';
import { BlockList } from '../thread/BlockList';
import { BlockView, type Opening } from '../thread/BlockView';
import { useThread } from '../thread/useThread';
import { Button } from '../ui/Button';
import { Choice } from '../ui/Choice';
import { Dot } from '../ui/Dot';
import { Header, RoundButton } from '../ui/Header';
import { Icon } from '../ui/Icon';
import { Empty, Problem } from '../ui/Notice';
import { Pills } from '../ui/Pills';
import { Screen } from '../ui/Screen';
import { Sheet } from '../ui/Sheet';
import { ChatSkeleton } from '../ui/Skeleton';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { useToast } from '../ui/Toast';
import { Typing } from '../ui/Typing';
import { ConnectionLine } from './ConnectionLine';

const PRIORITIES: { key: Priority; label: string }[] = [
  { key: 'later', label: 'Later' },
  { key: 'normal', label: 'Normal' },
  { key: 'urgent', label: 'Urgent' },
];

type Asked = 'stop' | 'cancel' | null;
const ASKED = {
  stop: { title: 'Stop the agents on this task?', label: 'Stop the agents', keep: 'Keep working' },
  cancel: { title: 'Cancel this task?', label: 'Cancel the task', keep: 'Keep the task' },
};

function TaskMenu({ project, task, open, onClose }: { project: string; task: TaskRow; open: boolean; onClose: () => void }) {
  const styles = useStyles();
  const { run, busy } = useDo();
  const { refresh } = useTasks(project);
  const tell = useToast();
  const [asked, setAsked] = useState<Asked>(null);
  const over = task.status === 'done' || task.status === 'cancelled';

  function close() {
    onClose();
    setAsked(null);
  }

  async function edit(change: Omit<TaskEdit, 'task'>, done: string) {
    const answer = await run('tasks.update', { project, items: [{ task: task.task, ...change }] }, null);
    const [result] = answer ?? [];
    if (result === undefined) {
      return;
    }
    if ('reason' in result) {
      tell.fail(result.reason);
      return;
    }
    tell.say(done);
    void refresh();
    close();
  }

  async function confirm() {
    if (asked === 'cancel') {
      await edit({ state: 'cancel', reason: 'Cancelled from the phone' }, 'Cancelled');
      return;
    }
    if ((await run('projects.stop', { project, target: { task: task.task } }, 'Stopped')) !== null) {
      close();
    }
  }

  return (
    <Sheet open={open} title={asked === null ? taskLabel(task.number) : ASKED[asked].title} onClose={close}>
      {asked !== null ? (
        <View style={styles.confirm}>
          <Button label={ASKED[asked].label} look="danger" busy={busy} onPress={() => void confirm()} />
          <Button label={ASKED[asked].keep} disabled={busy} onPress={() => setAsked(null)} />
        </View>
      ) : (
        <>
          {over ? null : (
            <View style={styles.priority}>
              <Text kind="smallStrong" tone="muted" style={styles.label}>
                Priority
              </Text>
              <Pills pills={PRIORITIES} chosen={task.priority} onChoose={(priority) => void edit({ priority }, 'Priority changed')} />
            </View>
          )}
          {task.live ? <Choice title="Stop the agents" onPress={() => setAsked('stop')} /> : null}
          {over ? (
            <Choice title="Reopen" onPress={() => void edit({ state: 'reopen' }, 'Reopened')} />
          ) : (
            <Choice title="Cancel the task" tone="error" onPress={() => setAsked('cancel')} />
          )}
        </>
      )}
    </Sheet>
  );
}

function TaskHead({ project, task, onAgent }: { project: string; task: TaskRow; onAgent: Opening['onThread'] }) {
  const styles = useStyles();
  const row = latestRunOf(useRuns(project).value ?? [], task.task);
  return (
    <View style={styles.head}>
      <Text kind="title" numberOfLines={3} selectable>
        {task.title}
      </Text>
      <View style={styles.state}>
        <Dot {...statusDot(task)} />
        <Text kind="small" tone={task.needs_you > 0 ? 'ask' : 'muted'}>
          {task.state}
        </Text>
      </View>
      {row === null ? null : (
        <Tap label={`${row.name}, ${phaseLabel(row)}`} onPress={() => onAgent?.({ agent: row.run.agent, run: row.run.id }, row.name)} style={styles.agent}>
          {isWorking(row) ? <Spinner size={13} tone="muted" /> : <Dot tone={row.phase === 'failed' ? 'error' : 'dim'} hollow={!isOver(row)} />}
          <Text kind="row" numberOfLines={1} style={styles.grow}>
            {row.name}
          </Text>
          <Text kind="small" tone="dim">
            {phaseLabel(row)}
          </Text>
          <Icon of={ChevronRight} size={18} tone="dim" />
        </Tap>
      )}
    </View>
  );
}

export function TaskScreen({ route, navigation }: ScreenProps<'Task'>) {
  const { project, task: id } = route.params;
  const { client } = useLink();
  const tasks = useTasks(project).value;
  const task = tasks?.find((row) => row.task === id) ?? null;
  const thread = useThread(project, id, client);
  const { run, busy } = useDo();
  const [draft, setDraft] = useState('');
  const [menu, setMenu] = useState(false);
  const blocks = useMemo(() => blocksOfThread(thread.items ?? []), [thread.items]);
  const opening = useMemo<Opening>(
    () => ({
      onTask: (number) => {
        const other = tasks?.find((row) => row.number === number);
        if (other !== undefined && other.task !== id) {
          navigation.push('Task', { project, task: other.task });
        }
      },
      onThread: (to, title) => navigation.navigate('Thread', { project, thread: to, title }),
      onAction: (action) => navigation.navigate('WaitingEntry', { id: `${project}/held/${action}` }),
      onWaiting: () => navigation.navigate('Tabs', { screen: 'Waiting' }),
    }),
    [navigation, project, tasks, id],
  );

  async function comment() {
    const body = draft.trim();
    if ((await run('comments.post', { project, on: id, body }, null)) !== null) {
      setDraft((now) => (now.trim() === body ? '' : now));
    }
  }

  return (
    <Screen>
      <Header title={task === null ? 'Task' : taskLabel(task.number)} onBack={() => navigation.goBack()}>
        {task?.status === 'in_review' ? <RoundButton label="See the changes" icon={FileDiff} onPress={() => navigation.navigate('Merge', { project, task: id })} /> : null}
        {task === null ? null : <RoundButton label="Change the task" icon={Ellipsis} onPress={() => setMenu(true)} />}
      </Header>
      <ConnectionLine />
      <Typing>
        {task === null ? null : <TaskHead project={project} task={task} onAgent={opening.onThread} />}
        {thread.items !== null ? (
          <BlockList
            blocks={blocks}
            earlier={false}
            onEarlier={() => undefined}
            render={(block) => <BlockView block={block} project={project} opening={opening} named />}
            live={null}
            empty={<Empty text="No updates yet." />}
          />
        ) : thread.problem !== null ? (
          <Problem text="This task did not load." onRetry={thread.reload} />
        ) : (
          <ChatSkeleton />
        )}
        <Composer draft={draft} placeholder="Comment on this task" canSend={client !== null && !busy} problem={null} onDraft={setDraft} onSend={() => void comment()} />
      </Typing>
      {task === null ? null : <TaskMenu project={project} task={task} open={menu} onClose={() => setMenu(false)} />}
    </Screen>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    head: { gap: space.sm, paddingHorizontal: space.lg, paddingBottom: space.sm },
    state: { flexDirection: 'row', alignItems: 'center', gap: space.sm },
    agent: { flexDirection: 'row', alignItems: 'center', gap: space.md, minHeight: touchTarget, marginTop: space.xs, paddingHorizontal: space.lg, borderRadius: radius.lg, backgroundColor: color.raised },
    grow: { flex: 1 },
    confirm: { gap: space.sm, paddingHorizontal: space.sm },
    priority: { marginHorizontal: -space.sm, paddingBottom: space.sm },
    label: { paddingHorizontal: space.lg },
  }),
);
