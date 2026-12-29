import { StyleSheet, View } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import type { Question } from '../thread/blocks';

export function QuestionCard({ question, disabled, onChoose }: { question: Question; disabled: boolean; onChoose: (answer: string) => void }) {
  const styles = useStyles();
  return (
    <View style={styles.options}>
      {question.options.map(({ label, description, recommended }) => (
        <Tap key={label} label={label} disabled={disabled} onPress={() => onChoose(label)} style={styles.option}>
          <View style={styles.head}>
            <Text kind="row" style={styles.shrink}>
              {label}
            </Text>
            {recommended ? (
              <Text kind="small" tone="dim">
                Recommended
              </Text>
            ) : null}
          </View>
          {description === '' ? null : (
            <Text kind="small" tone="muted">
              {description}
            </Text>
          )}
        </Tap>
      ))}
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    options: { gap: space.sm },
    option: { gap: 2, minHeight: touchTarget, justifyContent: 'center', paddingHorizontal: space.lg, paddingVertical: space.md, borderRadius: radius.md, backgroundColor: color.raised },
    head: { flexDirection: 'row', alignItems: 'baseline', gap: space.sm },
    shrink: { flexShrink: 1 },
  }),
);
