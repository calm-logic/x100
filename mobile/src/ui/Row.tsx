import { ChevronRight } from 'lucide-react-native';
import type { ReactNode } from 'react';
import { StyleSheet, View } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { space } from '../theme/tokens';
import { Icon } from './Icon';
import { Tap } from './Tap';
import { Text } from './Text';

type Props = {
  title: string;
  label?: string;
  lead?: ReactNode;
  line?: ReactNode;
  time?: string | null;
  end?: ReactNode;
  titleLines?: number;
  quiet?: boolean;
  indent?: number;
  chevron?: boolean;
  onPress: () => void;
  onLongPress?: () => void;
};

export function Row({ title, label, lead, line, time = null, end, titleLines = 1, quiet = false, indent = 0, chevron = false, onPress, onLongPress }: Props) {
  const styles = useStyles();
  return (
    <Tap label={label ?? title} onPress={onPress} onLongPress={onLongPress} style={[styles.row, { paddingLeft: space.lg + indent * space.lg }]}>
      {lead === undefined ? null : <View style={styles.lead}>{lead}</View>}
      <View style={styles.words}>
        <View style={styles.top}>
          <Text kind="row" tone={quiet ? 'dim' : 'text'} numberOfLines={titleLines} style={styles.grow}>
            {title}
          </Text>
          {time === null ? null : (
            <Text kind="small" tone="dim">
              {time}
            </Text>
          )}
        </View>
        {line === undefined && end === undefined ? null : (
          <View style={styles.bottom}>
            <View style={styles.grow}>
              {typeof line === 'string' ? (
                <Text kind="small" tone="dim" numberOfLines={1}>
                  {line}
                </Text>
              ) : (
                line
              )}
            </View>
            {end}
          </View>
        )}
      </View>
      {chevron ? <Icon of={ChevronRight} size={18} tone="dim" /> : null}
    </Tap>
  );
}

const useStyles = themed(() =>
  StyleSheet.create({
    row: { flexDirection: 'row', alignItems: 'center', gap: space.md, minHeight: 64, paddingRight: space.lg, paddingVertical: 11 },
    lead: { width: 16, alignItems: 'center' },
    words: { flex: 1, gap: 3 },
    top: { flexDirection: 'row', alignItems: 'baseline', gap: space.sm },
    bottom: { flexDirection: 'row', alignItems: 'center', gap: space.sm },
    grow: { flex: 1 },
  }),
);
