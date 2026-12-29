import { StyleSheet, TextInput, View, type TextInputProps } from 'react-native';
import { themed, useTheme } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Text } from './Text';

type Props = Omit<TextInputProps, 'style' | 'placeholderTextColor'> & { label: string; problem?: string | null; tall?: boolean };

export function Field({ label, problem = null, tall = false, ...input }: Props) {
  const styles = useStyles();
  const { color } = useTheme();
  return (
    <View style={styles.field}>
      <Text kind="smallStrong" tone="muted">
        {label}
      </Text>
      <TextInput {...input} multiline={tall} accessibilityLabel={label} placeholderTextColor={color.dim} style={[styles.input, tall && styles.tall]} />
      {problem === null ? null : (
        <Text kind="small" tone="error" accessibilityLiveRegion="polite">
          {problem}
        </Text>
      )}
    </View>
  );
}

const useStyles = themed(({ color, text }) =>
  StyleSheet.create({
    field: { gap: space.sm },
    input: { ...text.body, lineHeight: undefined, minHeight: touchTarget + 2, paddingHorizontal: space.lg, borderRadius: radius.md, backgroundColor: color.raised, color: color.text },
    tall: { minHeight: 110, maxHeight: 220, paddingVertical: space.md, textAlignVertical: 'top' },
  }),
);
