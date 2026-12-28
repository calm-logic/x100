import { ArrowDown } from 'lucide-react-native';
import { useCallback, useRef, useState, type ReactElement, type ReactNode } from 'react';
import { FlatList, StyleSheet, View, type NativeScrollEvent, type NativeSyntheticEvent } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Icon } from '../ui/Icon';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import type { Block } from './blocks';

const NEAR_END = 240;

type Props = {
  blocks: Block[];
  earlier: boolean;
  onEarlier: () => void;
  render: (block: Block) => ReactElement;
  live: ReactNode;
  empty: ReactNode;
};

export function BlockList({ blocks, earlier, onEarlier, render, live, empty }: Props) {
  const styles = useStyles();
  const list = useRef<FlatList<Block>>(null);
  const [away, setAway] = useState(false);
  const onScroll = useCallback(({ nativeEvent }: NativeSyntheticEvent<NativeScrollEvent>) => setAway(nativeEvent.contentOffset.y > NEAR_END), []);
  if (blocks.length === 0) {
    return (
      <View style={styles.fill}>
        <View style={styles.fill}>{empty}</View>
        <View style={styles.liveAlone}>{live}</View>
      </View>
    );
  }
  return (
    <View style={styles.fill}>
      <FlatList
        ref={list}
        inverted
        data={[...blocks].reverse()}
        keyExtractor={(block) => block.id}
        renderItem={({ item }) => <View style={styles.item}>{render(item)}</View>}
        ListHeaderComponent={<View style={styles.item}>{live}</View>}
        ListFooterComponent={
          earlier ? (
            <View style={styles.earlier}>
              <Spinner size={16} tone="dim" />
            </View>
          ) : undefined
        }
        onEndReached={earlier ? onEarlier : undefined}
        onEndReachedThreshold={1.5}
        onScroll={onScroll}
        scrollEventThrottle={64}
        maintainVisibleContentPosition={{ minIndexForVisible: 1, autoscrollToTopThreshold: NEAR_END }}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="interactive"
        initialNumToRender={12}
        windowSize={9}
        contentContainerStyle={styles.inside}
      />
      {away ? (
        <Tap label="Go to the latest" onPress={() => list.current?.scrollToOffset({ offset: 0, animated: true })} style={styles.down}>
          <Icon of={ArrowDown} size={18} />
        </Tap>
      ) : null}
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    fill: { flex: 1 },
    inside: { paddingHorizontal: space.lg, paddingVertical: space.sm },
    item: { paddingVertical: space.sm },
    liveAlone: { paddingHorizontal: space.lg },
    earlier: { alignItems: 'center', padding: space.lg },
    down: {
      position: 'absolute',
      right: space.lg,
      bottom: space.sm,
      width: 44,
      height: 44,
      alignItems: 'center',
      justifyContent: 'center',
      borderRadius: radius.pill,
      backgroundColor: color.mine,
      elevation: 3,
    },
  }),
);
