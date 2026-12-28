import { FlashList, type FlashListRef } from '@shopify/flash-list';
import { ChevronDown, ChevronRight } from 'lucide-react-native';
import { memo, useCallback, useImperativeHandle, useMemo, useRef, useState, type ReactElement, type Ref } from 'react';
import { ScrollView, StyleSheet, useWindowDimensions, View } from 'react-native';
import Animated, { useAnimatedStyle, useSharedValue, type SharedValue } from 'react-native-reanimated';
import type { DiffLine } from '../gateway/protocol';
import { Pieces } from '../markdown/CodeText';
import { useSettings } from '../settings/SettingsProvider';
import { TEXT_SCALE } from '../settings/settings';
import { themed } from '../theme/ThemeProvider';
import { space } from '../theme/tokens';
import { Icon } from '../ui/Icon';
import { LineCounts } from '../ui/LineCounts';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { longestLine, rowsOf, type DiffRow, type Drawn, type FileRow, type LineRow } from './rows';

const CODE_SIZE = 12;
const CHAR_WIDTH = 0.602;
const GUTTER = 46;

export type OnLine = (path: string, line: DiffLine) => void;
export type DiffHandle = { showFile: (path: string) => void };

type Props = {
  files: Drawn[];
  more: boolean;
  onMore: () => void;
  onLine?: OnLine;
  head: ReactElement;
  room: number;
  ref?: Ref<DiffHandle>;
};

const WORDS: Record<string, string> = { added: 'New', deleted: 'Deleted', renamed: 'Renamed' };

function FileHead({ row, width, moved, onFold }: { row: FileRow; width: number; moved: SharedValue<number>; onFold: (path: string) => void }) {
  const styles = useStyles();
  const { file, added, removed, folded } = row;
  const still = useAnimatedStyle(() => ({ transform: [{ translateX: moved.value }] }));
  const name = file.path.split('/').at(-1) ?? file.path;
  const folder = file.path.slice(0, -name.length).replace(/\/$/, '');
  const word = WORDS[file.status];
  return (
    <Animated.View style={[{ width }, still]}>
      <Tap label={file.path} expanded={!folded} onPress={() => onFold(file.path)} style={styles.file}>
        <Icon of={folded ? ChevronRight : ChevronDown} size={16} tone="dim" />
        <View style={styles.fileWords}>
          <Text kind="row" numberOfLines={1} ellipsizeMode="middle">
            {name}
          </Text>
          {folder === '' ? null : (
            <Text kind="small" tone="dim" numberOfLines={1} ellipsizeMode="head">
              {folder}
            </Text>
          )}
        </View>
        {word === undefined ? null : (
          <Text kind="small" tone="dim">
            {word}
          </Text>
        )}
        <LineCounts added={added} removed={removed} />
      </Tap>
    </Animated.View>
  );
}

const CodeLine = memo(function CodeLine({ row, wrap, onLine }: { row: LineRow; wrap: boolean; onLine?: OnLine }) {
  const styles = useStyles();
  const { line, pieces } = row;
  const shade = line.kind === 'added' ? styles.added : line.kind === 'removed' ? styles.removed : null;
  const inside = (
    <>
      <Text kind="code" tone="dim" style={styles.number}>
        {line.kind === 'removed' ? line.old : line.new}
      </Text>
      <Text kind="code" tone="body" style={[styles.code, wrap && styles.wrapped]}>
        {line.kind === 'added' ? '+ ' : line.kind === 'removed' ? '- ' : '  '}
        <Pieces pieces={pieces} />
      </Text>
    </>
  );
  if (onLine === undefined) {
    return <View style={[styles.line, shade]}>{inside}</View>;
  }
  return (
    <Tap label={`Comment on line ${line.new ?? line.old}`} onPress={() => onLine(row.path, line)} style={[styles.line, shade]}>
      {inside}
    </Tap>
  );
});

export function DiffView({ files, more, onMore, onLine, head, room, ref }: Props) {
  const styles = useStyles();
  const { width } = useWindowDimensions();
  const { wrapCode, textSize } = useSettings().settings;
  const [folded, setFolded] = useState<Set<string>>(new Set());
  const list = useRef<FlashListRef<DiffRow>>(null);
  const moved = useSharedValue(0);
  const rows = useMemo(() => rowsOf(files, folded), [files, folded]);
  const heads = useMemo(() => rows.flatMap((row, index) => (row.type === 'file' ? [index] : [])), [rows]);
  const widest = useMemo(() => longestLine(files), [files]);
  const inside = wrapCode ? width : Math.max(width, GUTTER + space.lg + (widest + 3) * CODE_SIZE * CHAR_WIDTH * TEXT_SCALE[textSize]);

  useImperativeHandle(ref, () => ({
    showFile: (path) => {
      const index = rows.findIndex((row) => row.type === 'file' && row.key === path);
      if (index >= 0) {
        void list.current?.scrollToIndex({ index, animated: false });
      }
    },
  }));

  const fold = useCallback((path: string) => {
    setFolded((now) => {
      const next = new Set(now);
      if (!next.delete(path)) {
        next.add(path);
      }
      return next;
    });
  }, []);

  const drawn = (
    <View style={[wrapCode && styles.fill, { width: inside }]}>
      <FlashList
        ref={list}
        data={rows}
        keyExtractor={(row) => row.key}
        getItemType={(row) => row.type}
        stickyHeaderIndices={heads}
        ListHeaderComponent={<View style={{ width }}>{head}</View>}
        ListFooterComponent={
          more ? (
            <View style={[styles.more, { width }]}>
              <Spinner size={16} tone="dim" />
            </View>
          ) : null
        }
        onEndReached={more ? onMore : undefined}
        contentContainerStyle={{ paddingBottom: room }}
        renderItem={({ item }) => {
          switch (item.type) {
            case 'file':
              return <FileHead row={item} width={width} moved={moved} onFold={fold} />;
            case 'line':
              return <CodeLine row={item} wrap={wrapCode} onLine={onLine} />;
            default:
              return (
                <Text kind="small" tone="dim" numberOfLines={1} style={[styles.note, { width }]}>
                  {item.text}
                </Text>
              );
          }
        }}
      />
    </View>
  );
  return wrapCode ? (
    drawn
  ) : (
    <ScrollView
      horizontal
      bounces={false}
      overScrollMode="never"
      showsHorizontalScrollIndicator={false}
      scrollEventThrottle={16}
      onScroll={({ nativeEvent }) => {
        moved.value = nativeEvent.contentOffset.x;
      }}
    >
      {drawn}
    </ScrollView>
  );
}

const useStyles = themed(({ color, text }) =>
  StyleSheet.create({
    fill: { flex: 1 },
    file: { flexDirection: 'row', alignItems: 'center', gap: space.sm, minHeight: 52, paddingHorizontal: space.md, backgroundColor: color.raised },
    fileWords: { flex: 1 },
    line: { flexDirection: 'row' },
    number: { width: GUTTER, flexShrink: 0, paddingRight: space.sm, textAlign: 'right', fontSize: text.code.fontSize - 2 },
    code: { fontSize: (text.code.fontSize / 13) * CODE_SIZE },
    wrapped: { flex: 1, minWidth: 0, paddingRight: space.md },
    added: { backgroundColor: color.addedBg },
    removed: { backgroundColor: color.removedBg },
    note: { paddingHorizontal: space.lg, paddingVertical: space.sm },
    more: { alignItems: 'center', padding: space.xl },
  }),
);
