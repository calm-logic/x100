import { useFocusEffect } from '@react-navigation/native';
import { useCallback, useMemo } from 'react';
import { StyleSheet, View } from 'react-native';
import { moment } from '../format/clock';
import { useLinks, type Link } from '../link/context';
import { everyWaiting, type PlacedEntry } from '../link/merged';
import { useGo } from '../navigation/routes';
import { LoadedList } from '../project/LoadedList';
import { Header } from '../ui/Header';
import { Row } from '../ui/Row';
import { Screen } from '../ui/Screen';
import { Text } from '../ui/Text';
import { AnyConnectionLine } from './ConnectionLine';

function place({ projectName, computer }: PlacedEntry): string {
  return computer === null ? projectName : `${projectName} on ${computer}`;
}

function EntryRow({ entry, onOpen }: { entry: PlacedEntry; onOpen: () => void }) {
  return (
    <Row
      title={entry.label}
      label={[entry.label, place(entry), entry.away ? 'Offline' : null].filter(Boolean).join(', ')}
      time={moment(entry.since, Date.now())}
      line={
        <View style={styles.lines}>
          <Text kind="small" tone="body" numberOfLines={2}>
            {entry.title}
          </Text>
          <Text kind="small" tone="dim" numberOfLines={1}>
            {place(entry)}
          </Text>
        </View>
      }
      end={
        entry.away ? (
          <Text kind="small" tone="muted">
            Offline
          </Text>
        ) : undefined
      }
      chevron
      onPress={onOpen}
    />
  );
}

function WatchClosely({ link: { watchClosely } }: { link: Link }) {
  useFocusEffect(
    useCallback(() => {
      watchClosely(true);
      return () => watchClosely(false);
    }, [watchClosely]),
  );
  return null;
}

export function WaitingScreen() {
  const go = useGo();
  const { all } = useLinks();
  const value = useMemo(() => everyWaiting(all), [all]);

  return (
    <Screen>
      <Header title="Waiting on you" />
      <AnyConnectionLine />
      {all.map((link) => (
        <WatchClosely key={link.computer.id} link={link} />
      ))}
      <LoadedList
        rows={value}
        problem={all.find((link) => link.waiting.problem !== null)?.waiting.problem ?? null}
        refreshing={all.some((link) => link.waiting.refreshing)}
        onRefresh={() => all.forEach((link) => link.waiting.reload())}
        keyOf={(entry) => entry.id}
        render={(entry) => <EntryRow entry={entry} onOpen={() => go.navigate('WaitingEntry', { id: entry.id })} />}
        empty="Nothing is waiting."
      />
    </Screen>
  );
}

const styles = StyleSheet.create({ lines: { gap: 2 } });
