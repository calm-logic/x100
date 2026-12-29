import { Check, ChevronRight, type LucideIcon } from 'lucide-react-native';
import type { ReactNode } from 'react';
import { StyleSheet, View } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Icon } from './Icon';
import { Tap } from './Tap';
import { Text, type Tone } from './Text';

type Props = {
  title: string;
  line?: string;
  icon?: LucideIcon;
  lead?: ReactNode;
  value?: string;
  tone?: Tone;
  selected?: boolean;
  opens?: boolean;
  disabled?: boolean;
  onPress: () => void;
};

export function Choice({ title, line, icon, lead, value, tone = 'text', selected, opens = false, disabled, onPress }: Props) {
  const styles = useStyles();
  return (
    <Tap label={value === undefined ? title : `${title}, ${value}`} onPress={onPress} selected={selected} disabled={disabled} style={styles.row}>
      {lead}
      {icon === undefined ? null : <Icon of={icon} tone={tone === 'text' ? 'muted' : tone} />}
      <View style={styles.words}>
        <Text kind="row" tone={tone}>
          {title}
        </Text>
        {line === undefined ? null : (
          <Text kind="small" tone="dim">
            {line}
          </Text>
        )}
      </View>
      {value === undefined ? null : (
        <Text kind="small" tone="dim">
          {value}
        </Text>
      )}
      {selected === true ? <Icon of={Check} size={18} /> : null}
      {opens ? <Icon of={ChevronRight} size={18} tone="dim" /> : null}
    </Tap>
  );
}

const useStyles = themed(() =>
  StyleSheet.create({
    row: {
      flexDirection: 'row',
      alignItems: 'center',
      gap: space.md,
      minHeight: touchTarget + 4,
      paddingHorizontal: space.sm,
      paddingVertical: space.sm,
      borderRadius: radius.md,
    },
    words: { flex: 1, gap: 2 },
  }),
);
