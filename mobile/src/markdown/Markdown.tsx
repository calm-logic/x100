import { Square, SquareCheck } from 'lucide-react-native';
import { memo, useMemo, type ReactNode } from 'react';
import { Linking, ScrollView, StyleSheet, Text as Plain, View } from 'react-native';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { Icon } from '../ui/Icon';
import { Text, type Tone } from '../ui/Text';
import { CodeBlock } from './CodeBlock';
import { blocksOf, taskRuns, unescaped, webAddress, type Token, type Tokens } from './parse';

type OnTask = (number: number) => void;
type InlineProps = { tokens: Token[]; onTask?: OnTask };

const HEADINGS = ['title', 'title', 'strong'] as const;

function open(address: string): void {
  Linking.openURL(address).catch(() => undefined);
}

function Words({ text, onTask }: { text: string; onTask?: OnTask }) {
  const styles = useStyles();
  if (onTask === undefined) {
    return text;
  }
  return taskRuns(text).map((run, index) => {
    const { task } = run;
    return task === null ? (
      run.text
    ) : (
      <Plain key={index} accessibilityRole="link" style={styles.link} onPress={() => onTask(task)}>
        {run.text}
      </Plain>
    );
  });
}

function InlineToken({ token, onTask }: { token: Token; onTask?: OnTask }): ReactNode {
  const styles = useStyles();
  const inner = 'tokens' in token && token.tokens !== undefined ? <Inline tokens={token.tokens} onTask={onTask} /> : null;
  switch (token.type) {
    case 'strong':
      return <Plain style={styles.strong}>{inner}</Plain>;
    case 'em':
      return <Plain style={styles.em}>{inner}</Plain>;
    case 'del':
      return <Plain style={styles.del}>{inner}</Plain>;
    case 'codespan':
      return <Plain style={styles.code}>{unescaped((token as Tokens.Codespan).text)}</Plain>;
    case 'br':
      return '\n';
    case 'link': {
      const { href } = token as Tokens.Link;
      const address = webAddress(href);
      return address === null ? (
        <Plain style={styles.code}>{inner}</Plain>
      ) : (
        <Plain accessibilityRole="link" style={styles.link} onPress={() => open(address)}>
          {inner}
        </Plain>
      );
    }
    case 'image':
      return unescaped((token as Tokens.Image).text);
    default:
      return inner ?? <Words text={unescaped('text' in token ? String(token.text) : token.raw)} onTask={onTask} />;
  }
}

function Inline({ tokens, onTask }: InlineProps) {
  return tokens.map((token, index) => <InlineToken key={index} token={token} onTask={onTask} />);
}

function List({ list, onTask, tone }: { list: Tokens.List; onTask?: OnTask; tone: Tone }) {
  const styles = useStyles();
  const first = typeof list.start === 'number' ? list.start : 1;
  return (
    <View style={styles.list}>
      {list.items.map((item, index) => (
        <View key={index} style={styles.item}>
          {item.task ? (
            <View style={styles.check} accessibilityLabel={item.checked === true ? 'Done' : 'Not done'}>
              <Icon of={item.checked === true ? SquareCheck : Square} size={16} tone="dim" />
            </View>
          ) : (
            <Text tone="dim">{list.ordered ? `${first + index}.` : '•'}</Text>
          )}
          <View style={styles.itemBody}>
            <Blocks tokens={item.tokens.filter((token) => token.type !== 'space' && token.type !== 'checkbox')} onTask={onTask} tone={tone} />
          </View>
        </View>
      ))}
    </View>
  );
}

function Table({ table, onTask }: { table: Tokens.Table; onTask?: OnTask }) {
  const styles = useStyles();
  const widths = table.header.map((cell, column) => {
    const longest = Math.max(cell.text.length, ...table.rows.map((row) => row[column]?.text.length ?? 0));
    return Math.min(240, Math.max(64, longest * 8 + space.lg));
  });
  return (
    <ScrollView horizontal showsHorizontalScrollIndicator={false}>
      <View>
        {[table.header, ...table.rows].map((row, index) => (
          <View key={index} style={[styles.tableRow, index > 0 && styles.tableLine]}>
            {row.map((cell, column) => (
              <View key={column} style={[styles.cell, { width: widths[column] }]}>
                <Text kind={index === 0 ? 'smallStrong' : 'small'} tone={index === 0 ? 'text' : 'body'}>
                  <Inline tokens={cell.tokens} onTask={onTask} />
                </Text>
              </View>
            ))}
          </View>
        ))}
      </View>
    </ScrollView>
  );
}

function BlockToken({ token, onTask, tone }: { token: Token; onTask?: OnTask; tone: Tone }) {
  const styles = useStyles();
  switch (token.type) {
    case 'heading': {
      const heading = token as Tokens.Heading;
      return (
        <Text kind={HEADINGS[heading.depth - 1] ?? 'strong'} style={styles.heading} accessibilityRole="header" selectable>
          <Inline tokens={heading.tokens} onTask={onTask} />
        </Text>
      );
    }
    case 'code': {
      const { text, lang } = token as Tokens.Code;
      return <CodeBlock code={text} language={lang?.split(/\s/)[0] || null} />;
    }
    case 'list':
      return <List list={token as Tokens.List} onTask={onTask} tone={tone} />;
    case 'table':
      return <Table table={token as Tokens.Table} onTask={onTask} />;
    case 'hr':
      return <View style={styles.rule} />;
    case 'blockquote':
      return (
        <View style={styles.quote}>
          <Blocks tokens={(token as Tokens.Blockquote).tokens} onTask={onTask} tone="muted" />
        </View>
      );
    default: {
      const inner = 'tokens' in token && token.tokens !== undefined ? token.tokens : null;
      return (
        <Text tone={tone} selectable>
          {inner === null ? <Words text={unescaped('text' in token ? String(token.text) : token.raw).trim()} onTask={onTask} /> : <Inline tokens={inner} onTask={onTask} />}
        </Text>
      );
    }
  }
}

function Blocks({ tokens, onTask, tone }: { tokens: Token[]; onTask?: OnTask; tone: Tone }) {
  const styles = useStyles();
  return (
    <View style={styles.blocks}>
      {tokens
        .filter((token) => token.type !== 'space')
        .map((token, index) => (
          <BlockToken key={index} token={token} onTask={onTask} tone={tone} />
        ))}
    </View>
  );
}

export const Markdown = memo(function Markdown({ text, onTask, tone = 'body' }: { text: string; onTask?: OnTask; tone?: Tone }) {
  const tokens = useMemo(() => blocksOf(text), [text]);
  return <Blocks tokens={tokens} onTask={onTask} tone={tone} />;
});

const useStyles = themed(({ color, text }) =>
  StyleSheet.create({
    blocks: { gap: space.md },
    heading: { marginTop: space.xs },
    strong: { fontFamily: text.strong.fontFamily, color: color.text },
    em: { fontStyle: 'italic' },
    del: { textDecorationLine: 'line-through' },
    code: { fontFamily: text.code.fontFamily, fontSize: text.code.fontSize + 1, color: color.text },
    link: { color: color.link },
    list: { gap: space.sm },
    item: { flexDirection: 'row', gap: space.sm },
    itemBody: { flex: 1 },
    check: { paddingTop: 3 },
    tableRow: { flexDirection: 'row' },
    tableLine: { borderTopWidth: StyleSheet.hairlineWidth, borderTopColor: color.line },
    cell: { paddingRight: space.md, paddingVertical: space.sm },
    rule: { height: StyleSheet.hairlineWidth, backgroundColor: color.line },
    quote: { paddingVertical: space.sm, paddingHorizontal: space.md, borderRadius: radius.md, backgroundColor: color.raised },
  }),
);
