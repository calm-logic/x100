import { useCallback, useRef, useState } from 'react';
import { StyleSheet, View } from 'react-native';
import { age } from '../format/clock';
import { toGatewayError } from '../gateway/errors';
import { callMethod } from '../gateway/methods';
import type { Commit } from '../gateway/protocol';
import { useLink, useProject } from '../link/LinkProvider';
import type { ScreenProps } from '../navigation/routes';
import { LoadedList } from '../project/LoadedList';
import { useLoaded } from '../project/useLoaded';
import { space } from '../theme/tokens';
import { Header } from '../ui/Header';
import { Row } from '../ui/Row';
import { Screen } from '../ui/Screen';
import { Spinner } from '../ui/Spinner';
import { useToast } from '../ui/Toast';
import { useNow } from '../ui/useNow';
import { ConnectionLine } from './ConnectionLine';

type Later = { head: string; commits: Commit[]; more: boolean };

export function ChangesScreen({ route, navigation }: ScreenProps<'Changes'>) {
  const { project } = route.params;
  const name = useProject(project)?.name;
  const now = useNow(60_000);
  const { client } = useLink();
  const { fail } = useToast();
  const { value, problem, refreshing, reload } = useLoaded(`history/${project}`, (live) => callMethod(live, 'git.history', { project, head: null, skip: 0 }));
  const [later, setLater] = useState<Later | null>(null);
  const reading = useRef(false);
  const kept = later !== null && later.head === value?.head ? later : null;
  const commits = value === null ? null : [...value.commits, ...(kept?.commits ?? [])];
  const more = kept?.more ?? value?.more ?? false;

  const loadMore = useCallback(async () => {
    if (client === null || value === null || !more || reading.current) {
      return;
    }
    reading.current = true;
    try {
      const { head } = value;
      const held = kept?.commits ?? [];
      const page = await callMethod(client, 'git.history', { project, head, skip: value.commits.length + held.length });
      setLater({ head, commits: [...held, ...page.commits], more: page.more });
    } catch (error) {
      fail(toGatewayError(error, 'protocol').message);
    } finally {
      reading.current = false;
    }
  }, [client, value, more, kept, project, fail]);

  return (
    <Screen>
      <Header title="Changes" line={name} onBack={() => navigation.goBack()} />
      <ConnectionLine />
      <LoadedList
        rows={commits}
        problem={problem}
        refreshing={refreshing}
        onRefresh={reload}
        keyOf={(commit) => commit.commit}
        render={({ commit, subject, author, at }) => (
          <Row title={subject} titleLines={2} line={author} time={age(at, now)} onPress={() => navigation.navigate('Commit', { project, commit })} />
        )}
        empty="No changes yet."
        onEnd={() => void loadMore()}
        foot={
          more ? (
            <View style={styles.more}>
              <Spinner size={16} tone="dim" />
            </View>
          ) : undefined
        }
      />
    </Screen>
  );
}

const styles = StyleSheet.create({ more: { alignItems: 'center', padding: space.lg } });
