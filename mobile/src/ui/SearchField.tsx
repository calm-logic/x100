import { Search, X } from 'lucide-react-native';
import { StyleSheet, TextInput, View } from 'react-native';
import { themed, useTheme } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Icon } from './Icon';
import { Tap } from './Tap';

type Props = { value: string; placeholder: string; autoFocus?: boolean; onChange: (value: string) => void };

export function SearchField({ value, placeholder, autoFocus, onChange }: Props) {
  const styles = useStyles();
  const { color } = useTheme();
  return (
    <View style={styles.field}>
      <Icon of={Search} size={18} tone="dim" />
      <TextInput
        style={styles.input}
        value={value}
        onChangeText={onChange}
        autoFocus={autoFocus}
        placeholder={placeholder}
        placeholderTextColor={color.dim}
        accessibilityLabel={placeholder}
        autoCapitalize="none"
        autoCorrect={false}
        returnKeyType="search"
      />
      {value === '' ? null : (
        <Tap label="Clear" onPress={() => onChange('')} hitSlop={8} style={styles.clear}>
          <Icon of={X} size={16} tone="dim" />
        </Tap>
      )}
    </View>
  );
}

const useStyles = themed(({ color, text }) =>
  StyleSheet.create({
    field: {
      flexDirection: 'row',
      alignItems: 'center',
      gap: space.sm,
      minHeight: touchTarget - 4,
      marginHorizontal: space.lg,
      paddingHorizontal: space.md,
      borderRadius: radius.pill,
      backgroundColor: color.raised,
    },
    input: { ...text.body, lineHeight: undefined, flex: 1, paddingVertical: 0, color: color.text },
    clear: { width: 28, height: 28, borderRadius: radius.pill, alignItems: 'center', justifyContent: 'center' },
  }),
);
