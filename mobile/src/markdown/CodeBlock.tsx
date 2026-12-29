import { Copy } from 'lucide-react-native';
import { ScrollView, StyleSheet, View } from 'react-native';
import { useSettings } from '../settings/SettingsProvider';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { useCopy } from '../ui/copy';
import { Icon } from '../ui/Icon';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { CodeText } from './CodeText';

export function CodeBlock({ code, language }: { code: string; language: string | null }) {
  const styles = useStyles();
  const copy = useCopy();
  const { wrapCode } = useSettings().settings;
  const drawn = <CodeText code={code} language={language} />;
  return (
    <View style={styles.block}>
      <View style={styles.head}>
        <Text kind="small" tone="dim" style={styles.language}>
          {language ?? ''}
        </Text>
        <Tap label="Copy code" hitSlop={8} onPress={() => copy(code)} style={styles.copy}>
          <Icon of={Copy} size={15} tone="dim" />
        </Tap>
      </View>
      {wrapCode ? (
        <View style={styles.inside}>{drawn}</View>
      ) : (
        <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.inside}>
          {drawn}
        </ScrollView>
      )}
    </View>
  );
}

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    block: { borderRadius: radius.md, backgroundColor: color.raised, overflow: 'hidden' },
    head: { flexDirection: 'row', alignItems: 'center', paddingLeft: space.md, paddingRight: space.xs, height: 34 },
    language: { flex: 1 },
    copy: { width: 32, height: 32, borderRadius: radius.pill, alignItems: 'center', justifyContent: 'center' },
    inside: { paddingHorizontal: space.md, paddingBottom: space.md },
  }),
);
