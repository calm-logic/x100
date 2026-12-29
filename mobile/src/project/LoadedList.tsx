import type { ReactElement } from 'react';
import { FlatList, RefreshControl } from 'react-native';
import { useTheme } from '../theme/ThemeProvider';
import { space } from '../theme/tokens';
import { Empty, Problem } from '../ui/Notice';
import { RowSkeleton } from '../ui/Skeleton';

type Props<T> = {
  rows: T[] | null;
  problem: string | null;
  refreshing: boolean;
  onRefresh: () => void;
  keyOf: (row: T) => string;
  render: (row: T) => ReactElement;
  empty: string;
  head?: ReactElement;
  foot?: ReactElement;
  room?: number;
  onEnd?: () => void;
};

export function LoadedList<T>({ rows, problem, refreshing, onRefresh, keyOf, render, empty, head, foot, room = 0, onEnd }: Props<T>) {
  const { color } = useTheme();
  if (rows === null) {
    return problem === null ? <RowSkeleton /> : <Problem text={problem} onRetry={onRefresh} />;
  }
  return (
    <FlatList
      data={rows}
      keyExtractor={keyOf}
      renderItem={({ item }) => render(item)}
      ListEmptyComponent={<Empty text={empty} />}
      ListHeaderComponent={head}
      ListFooterComponent={foot}
      onEndReached={onEnd}
      onEndReachedThreshold={0.6}
      keyboardShouldPersistTaps="handled"
      keyboardDismissMode="on-drag"
      refreshControl={
        <RefreshControl refreshing={refreshing} onRefresh={onRefresh} tintColor={color.text} colors={[color.text]} progressBackgroundColor={color.raised} />
      }
      contentContainerStyle={{ flexGrow: 1, paddingBottom: space.xl + room }}
    />
  );
}
