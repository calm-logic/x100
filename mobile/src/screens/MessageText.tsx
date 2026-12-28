import { Platform, ScrollView, StyleSheet, Text, View } from 'react-native';
import { blocksOf, type Block, type Span } from '../chat/markdown';
import { color, radius, space, type } from '../theme/tokens';

function Spans({ spans }: { spans: Span[] }) {
  return spans.map((span, index) => (
    <Text key={index} style={span.style === 'plain' ? null : styles[span.style]}>
      {span.text}
    </Text>
  ));
}

function BlockView({ block }: { block: Block }) {
  if (block.kind === 'code') {
    return (
      <ScrollView horizontal style={styles.fence} contentContainerStyle={styles.fenceBody}>
        <Text selectable style={[styles.ink, styles.code]}>
          {block.text}
        </Text>
      </ScrollView>
    );
  }
  if (block.kind === 'item') {
    return (
      <View style={[styles.item, { paddingLeft: block.depth * space.md }]}>
        <Text style={styles.ink}>{block.marker}</Text>
        <Text selectable style={[styles.ink, styles.itemText]}>
          <Spans spans={block.spans} />
        </Text>
      </View>
    );
  }
  return (
    <Text selectable style={[styles.ink, block.kind === 'heading' && styles.heading]}>
      <Spans spans={block.spans} />
    </Text>
  );
}

export function MessageText({ text }: { text: string }) {
  return (
    <View style={styles.blocks}>
      {blocksOf(text).map((block, index) => (
        <BlockView key={index} block={block} />
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  blocks: { gap: space.sm },
  ink: { ...type.body, color: color.ink },
  heading: { ...type.strong, marginTop: space.xs },
  bold: { fontWeight: '600' },
  code: { fontFamily: Platform.select({ ios: 'Menlo', default: 'monospace' }), fontSize: 14 },
  fence: { borderRadius: radius, backgroundColor: color.field },
  fenceBody: { padding: space.md },
  item: { flexDirection: 'row', gap: space.sm },
  itemText: { flex: 1 },
});
