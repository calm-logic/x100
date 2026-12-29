import { useMemo, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { modelName } from '../format/provider';
import { capital } from '../format/values';
import { useLink } from '../link/LinkProvider';
import type { ScreenProps } from '../navigation/routes';
import { useTasks } from '../project/reads';
import { useDo } from '../project/useDo';
import { space } from '../theme/tokens';
import { blocksOfThread, runningWork, turnOf } from '../thread/blocks';
import { BlockList } from '../thread/BlockList';
import { BlockView, type Opening } from '../thread/BlockView';
import { LiveRow } from '../thread/LiveRow';
import { useThread } from '../thread/useThread';
import { Header } from '../ui/Header';
import { Empty, Problem } from '../ui/Notice';
import { ProviderLogo } from '../ui/ProviderLogo';
import { Screen } from '../ui/Screen';
import { ChatSkeleton } from '../ui/Skeleton';
import { Text } from '../ui/Text';
import { ConnectionLine } from './ConnectionLine';

export function ThreadScreen({ route, navigation }: ScreenProps<'Thread'>) {
  const { project, thread, title } = route.params;
  const { client } = useLink();
  const { bottom } = useSafeAreaInsets();
  const { items, info, problem, earlier, loadEarlier, reload } = useThread(project, thread, client);
  const tasks = useTasks(project, false).value;
  const { run } = useDo();
  const [stopping, setStopping] = useState(false);
  const blocks = useMemo(() => blocksOfThread(items ?? [], { given: true }), [items]);
  const turn = turnOf(items ?? []);
  const over = info?.state === 'ended' || info?.state === 'failed';
  const working = !over && (turn?.working ?? info?.state === 'running');

  const opening = useMemo<Opening>(
    () => ({
      onTask: (number) => {
        const task = tasks?.find((row) => row.number === number);
        if (task !== undefined) {
          navigation.navigate('Task', { project, task: task.task });
        }
      },
      onThread: (to, name) => navigation.push('Thread', { project, thread: to, title: name }),
      onCall: (call, name) => navigation.push('Thread', { project, thread: { agent: thread.agent, run: thread.run, call }, title: name }),
      onAction: (action) => navigation.navigate('WaitingEntry', { id: `${project}/held/${action}` }),
    }),
    [navigation, project, tasks, thread.agent, thread.run],
  );

  async function stop() {
    setStopping(true);
    if ((await run('agents.interrupt_turn', { project, agent: thread.agent }, null)) === null) {
      setStopping(false);
    }
  }

  const model = info?.model;
  return (
    <Screen>
      <Header
        title={title}
        line={
          model === undefined ? undefined : (
            <View style={styles.model}>
              <ProviderLogo model={model} size={12} />
              <Text kind="small" tone="dim" numberOfLines={1} style={styles.shrink}>
                {info?.effort === undefined ? modelName(model) : `${modelName(model)} ${capital(info.effort)}`}
              </Text>
            </View>
          )
        }
        onBack={() => navigation.goBack()}
      />
      <ConnectionLine />
      <View style={[styles.fill, { paddingBottom: bottom }]}>
        {items !== null ? (
          <BlockList
            blocks={blocks}
            earlier={earlier}
            onEarlier={loadEarlier}
            render={(block) => <BlockView block={block} project={project} opening={opening} />}
            live={
              working ? (
                <LiveRow
                  doing={runningWork(blocks)}
                  since={turn?.since ?? null}
                  stopping={stopping}
                  onStop={client === null || thread.call !== undefined ? undefined : () => void stop()}
                />
              ) : null
            }
            empty={<Empty text="Nothing here yet." />}
          />
        ) : problem !== null ? (
          <Problem text="This did not load." onRetry={reload} />
        ) : (
          <ChatSkeleton />
        )}
      </View>
    </Screen>
  );
}

const styles = StyleSheet.create({
  fill: { flex: 1 },
  model: { flexDirection: 'row', alignItems: 'center', gap: 6 },
  shrink: { flexShrink: 1 },
});
