import { useState } from 'react';
import { ScrollView, StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import type { ProjectSource } from '../gateway/protocol';
import { OnLink, useLink, useLinks } from '../link/context';
import type { ScreenProps } from '../navigation/routes';
import { readRepository } from '../project/list';
import { useDo } from '../project/useDo';
import { space } from '../theme/tokens';
import { Button } from '../ui/Button';
import { Field } from '../ui/Field';
import { Header } from '../ui/Header';
import { Pills } from '../ui/Pills';
import { Screen } from '../ui/Screen';
import { Typing } from '../ui/Typing';
import { ConnectionLine } from './ConnectionLine';

const MAX_NAME_CHARS = 80;

type From = 'new' | 'github' | 'gitlab';
const FROM = [
  { key: 'new' as const, label: 'Empty' },
  { key: 'github' as const, label: 'GitHub' },
  { key: 'gitlab' as const, label: 'GitLab' },
];

function sourceOf(from: From, text: string): ProjectSource | null {
  if (from === 'new') {
    const name = text.trim();
    return name === '' ? null : { kind: 'new', name };
  }
  const repository = readRepository(text);
  if (repository === null || (from === 'github' && repository.owner.includes('/'))) {
    return null;
  }
  return { kind: 'repository', provider: from, owner: repository.owner, repo: repository.repo };
}

export function NewProjectScreen({ navigation }: ScreenProps<'NewProject'>) {
  const { all } = useLinks();
  const [chosen, setChosen] = useState(() => (all.find(({ client }) => client !== null) ?? all[0]).computer.id);
  const link = all.find(({ computer }) => computer.id === chosen) ?? all[0];
  return (
    <OnLink link={link}>
      <NewProject navigation={navigation} onComputer={setChosen} />
    </OnLink>
  );
}

type Props = Pick<ScreenProps<'NewProject'>, 'navigation'> & { onComputer: (id: string) => void };

function NewProject({ navigation, onComputer }: Props) {
  const { all, several, created } = useLinks();
  const { computer } = useLink();
  const { bottom } = useSafeAreaInsets();
  const { run, busy, ready } = useDo();
  const [from, setFrom] = useState<From>('new');
  const [name, setName] = useState('');
  const [repository, setRepository] = useState('');
  const text = from === 'new' ? name : repository;
  const source = sourceOf(from, text);

  function changeRepository(next: string) {
    setRepository(next);
    setFrom(readRepository(next)?.provider ?? from);
  }

  function changeFrom(next: From) {
    setFrom(next);
    if (next !== 'new' && (readRepository(repository)?.provider ?? next) !== next) {
      setRepository('');
    }
  }

  async function create() {
    if (source === null) {
      return;
    }
    const made = await run('projects.create', { source, settings: null }, null, { onUnconfirmed: () => navigation.goBack() });
    if (made !== null) {
      created(made.project, computer.id);
      navigation.replace('Chat', { project: made.project });
    }
  }

  return (
    <Screen>
      <Header title="New project" onBack={() => navigation.goBack()} />
      <ConnectionLine />
      <Typing>
        <ScrollView keyboardShouldPersistTaps="handled" contentContainerStyle={styles.body}>
          {several ? (
            <View style={styles.pills}>
              <Pills pills={all.map(({ computer: { id, name } }) => ({ key: id, label: name }))} chosen={computer.id} onChoose={busy ? () => undefined : onComputer} />
            </View>
          ) : null}
          <View style={styles.pills}>
            <Pills pills={FROM} chosen={from} onChoose={changeFrom} />
          </View>
          {from === 'new' ? (
            <Field key="name" label="Name" value={name} onChangeText={setName} maxLength={MAX_NAME_CHARS} editable={!busy} autoFocus returnKeyType="done" onSubmitEditing={() => void create()} />
          ) : (
            <Field
              key="repository"
              label="Repository"
              value={repository}
              onChangeText={changeRepository}
              editable={!busy}
              autoFocus
              autoCapitalize="none"
              autoCorrect={false}
              placeholder="owner/repo"
              returnKeyType="done"
              onSubmitEditing={() => void create()}
            />
          )}
        </ScrollView>
        <View style={[styles.foot, { paddingBottom: bottom + space.lg }]}>
          <Button
            label={busy ? (from === 'new' ? 'Creating' : 'Cloning') : 'Create project'}
            look="filled"
            busy={busy}
            disabled={!ready || source === null}
            onPress={() => void create()}
          />
        </View>
      </Typing>
    </Screen>
  );
}

const styles = StyleSheet.create({
  body: { padding: space.lg, gap: space.lg },
  pills: { marginHorizontal: -space.lg },
  foot: { paddingHorizontal: space.lg, paddingTop: space.sm },
});
