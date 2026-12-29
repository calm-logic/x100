import { useFocusEffect } from '@react-navigation/native';
import { useCallback } from 'react';
import { StyleSheet, View } from 'react-native';
import { moment } from '../format/clock';
import { useLink } from '../link/LinkProvider';
import { useGo } from '../navigation/routes';
import { LoadedList } from '../project/LoadedList';
import { useWaiting } from '../project/reads';
import { Header } from '../ui/Header';
import { Row } from '../ui/Row';
import { Screen } from '../ui/Screen';
import { Text } from '../ui/Text';
import type { WaitingEntry } from '../waiting/items';
import { ConnectionLine } from './ConnectionLine';

function EntryRow({ entry, onOpen }: { entry: WaitingEntry; onOpen: () => void }) {
  return (
    <Row
      title={entry.label}
      label={`${entry.label}, ${entry.projectName}`}
      time={moment(entry.since, Date.now())}
      line={
        <View style={styles.lines}>
          <Text kind="small" tone="body" numberOfLines={2}>
            {entry.title}
          </Text>
          <Text kind="small" tone="dim" numberOfLines={1}>
            {entry.projectName}
          </Text>
        </View>
      }
      chevron
      onPress={onOpen}
    />
  );
}

export function WaitingScreen() {
  const go = useGo();
  const { watchClosely } = useLink();
  const { value, problem, refreshing, reload } = useWaiting();
  useFocusEffect(
    useCallback(() => {
      watchClosely(true);
      return () => watchClosely(false);
    }, [watchClosely]),
  );

  return (
    <Screen>
      <Header title="Waiting on you" />
      <ConnectionLine />
      <LoadedList
        rows={value}
        problem={problem}
        refreshing={refreshing}
        onRefresh={reload}
        keyOf={(entry) => entry.id}
        render={(entry) => <EntryRow entry={entry} onOpen={() => go.navigate('WaitingEntry', { id: entry.id })} />}
        empty="Nothing is waiting."
      />
    </Screen>
  );
}

const styles = StyleSheet.create({ lines: { gap: 2 } });
