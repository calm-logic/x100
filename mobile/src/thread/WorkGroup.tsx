import { Brain, ChevronDown, ChevronRight, FileText, Pencil, Search, SquareTerminal, Wrench, type LucideIcon } from 'lucide-react-native';
import { memo, useState } from 'react';
import { ScrollView, StyleSheet, View } from 'react-native';
import { took } from '../format/clock';
import { counted } from '../format/values';
import { Pieces } from '../markdown/CodeText';
import { highlight } from '../markdown/highlight';
import { Markdown } from '../markdown/Markdown';
import { themed } from '../theme/ThemeProvider';
import { radius, space } from '../theme/tokens';
import { useCopy } from '../ui/copy';
import { Icon } from '../ui/Icon';
import { LineCounts } from '../ui/LineCounts';
import { Tap } from '../ui/Tap';
import { Text } from '../ui/Text';
import { summaryOf, type Call, type Part, type WorkBlock } from './blocks';
import { callInput, callOutput, type CallKind, type Edit } from './calls';

const ICONS: Record<CallKind, LucideIcon> = {
  change: Pencil,
  command: SquareTerminal,
  read: FileText,
  search: Search,
  x100: Wrench,
  other: Wrench,
};
const SHOWN_LINES = 40;
const SHOWN_CHARS = 6_000;
const SLOW_MS = 1_000;

function Sample({ text, failed = false }: { text: string; failed?: boolean }) {
  const styles = useStyles();
  const copy = useCopy();
  const [whole, setWhole] = useState(false);
  const lines = text.trimEnd().split('\n');
  const long = lines.length > SHOWN_LINES || text.length > SHOWN_CHARS;
  const shown = whole || !long ? text.trimEnd() : lines.slice(0, SHOWN_LINES).join('\n').slice(0, SHOWN_CHARS);
  return (
    <View style={styles.sample}>
      <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.sampleInside}>
        <Text kind="code" tone={failed ? 'error' : 'body'} selectable>
          {shown}
        </Text>
      </ScrollView>
      <View style={styles.sampleActions}>
        {long ? (
          <Tap label={whole ? 'Show less' : 'Show more'} hitSlop={8} onPress={() => setWhole(!whole)} style={styles.textButton}>
            <Text kind="smallStrong" tone="muted">
              {whole ? 'Show less' : 'Show more'}
            </Text>
          </Tap>
        ) : null}
        <Tap label="Copy text" hitSlop={8} onPress={() => copy(text)} style={styles.textButton}>
          <Text kind="smallStrong" tone="muted">
            Copy
          </Text>
        </Tap>
      </View>
    </View>
  );
}

function EditLines({ edit }: { edit: Edit }) {
  const styles = useStyles();
  const [whole, setWhole] = useState(false);
  const lines = whole ? edit.lines : edit.lines.slice(0, SHOWN_LINES);
  const drawn = highlight(lines.map((line) => line.replace(/^[+-]/, '')).join('\n'), edit.path);
  return (
    <View style={styles.sample}>
      <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={styles.editInside}>
        <View style={styles.editLines}>
          {lines.map((line, index) => (
            <View key={index} style={[styles.editLine, line.startsWith('+') && styles.added, line.startsWith('-') && styles.removed]}>
              <Text kind="code" tone="body">
                {line.startsWith('+') || line.startsWith('-') ? `${line[0]} ` : '  '}
                <Pieces pieces={drawn[index] ?? []} />
              </Text>
            </View>
          ))}
        </View>
      </ScrollView>
      {edit.lines.length > SHOWN_LINES ? (
        <View style={styles.sampleActions}>
          <Tap label={whole ? 'Show less' : 'Show more'} hitSlop={8} onPress={() => setWhole(!whole)} style={styles.textButton}>
            <Text kind="smallStrong" tone="muted">
              {whole ? 'Show less' : `Show ${edit.lines.length - SHOWN_LINES} more lines`}
            </Text>
          </Tap>
        </View>
      ) : null}
    </View>
  );
}

function CallDetail({ call }: { call: Call }) {
  const styles = useStyles();
  if (call.edits.length > 0) {
    return (
      <View style={styles.detail}>
        {call.edits.map((edit, index) => (
          <View key={index} style={styles.edit}>
            <Text kind="small" tone="muted" selectable>
              {edit.path}
            </Text>
            <EditLines edit={edit} />
          </View>
        ))}
        {call.failed && call.output !== null ? <Sample text={call.output} failed /> : null}
      </View>
    );
  }
  const input = callInput(call.name, call.input);
  const output = call.output === null ? '' : callOutput(call.name, call.output);
  return (
    <View style={styles.detail}>
      {input === '' ? null : <Sample text={input} />}
      {output === '' ? null : <Sample text={output} failed={call.failed} />}
      {output === '' && !call.running ? (
        <Text kind="small" tone="dim">
          No output
        </Text>
      ) : null}
    </View>
  );
}

function titleOf(part: Part): string {
  if (part.type === 'thought') {
    return part.text.replace(/[*#`]/g, '').trim().split('\n')[0] ?? '';
  }
  return part.title;
}

const PartRow = memo(function PartRow({ part }: { part: Part }) {
  const styles = useStyles();
  const [open, setOpen] = useState(false);
  const thought = part.type === 'thought';
  const failed = !thought && part.failed;
  const time = !thought && part.until !== null && part.until - part.at >= SLOW_MS ? took(part.until - part.at) : null;
  const added = thought ? 0 : part.edits.reduce((sum, edit) => sum + edit.added, 0);
  const removed = thought ? 0 : part.edits.reduce((sum, edit) => sum + edit.removed, 0);
  return (
    <View>
      <Tap label={titleOf(part)} expanded={open} onPress={() => setOpen(!open)} style={styles.part}>
        <Icon of={thought ? Brain : ICONS[part.kind]} size={15} tone={failed ? 'error' : 'dim'} />
        <Text kind="small" tone={failed ? 'error' : 'muted'} numberOfLines={1} style={styles.partTitle}>
          {titleOf(part)}
        </Text>
        <LineCounts added={added} removed={removed} />
        {time === null ? null : (
          <Text kind="small" tone="dim">
            {time}
          </Text>
        )}
        <Icon of={open ? ChevronDown : ChevronRight} size={14} tone="dim" />
      </Tap>
      {!open ? null : thought ? (
        <View style={styles.detail}>
          <Markdown text={part.text} tone="muted" />
        </View>
      ) : (
        <CallDetail call={part} />
      )}
    </View>
  );
});

const FIRST_PARTS = 60;

export const WorkGroup = memo(function WorkGroup({ block }: { block: WorkBlock }) {
  const styles = useStyles();
  const [open, setOpen] = useState(false);
  const [whole, setWhole] = useState(false);
  const { text, failures, added, removed } = summaryOf(block);
  const hidden = whole ? 0 : Math.max(0, block.parts.length - FIRST_PARTS);
  return (
    <View>
      <Tap label={text} expanded={open} onPress={() => setOpen(!open)} style={styles.summary}>
        <Text kind="small" tone="dim" numberOfLines={1} style={styles.shrink}>
          {text}
        </Text>
        {failures === 0 ? null : (
          <Text kind="small" tone="error">
            {counted(failures, 'failed', 'failed')}
          </Text>
        )}
        <LineCounts added={added} removed={removed} />
        <Icon of={open ? ChevronDown : ChevronRight} size={14} tone="dim" />
      </Tap>
      {!open ? null : (
        <View style={styles.parts}>
          {hidden === 0 ? null : (
            <Tap label={`Show ${hidden} earlier`} onPress={() => setWhole(true)} style={styles.part}>
              <Text kind="smallStrong" tone="muted">
                {`Show ${hidden} earlier`}
              </Text>
            </Tap>
          )}
          {block.parts.slice(hidden).map((part) => (
            <PartRow key={part.id} part={part} />
          ))}
        </View>
      )}
    </View>
  );
});

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    summary: { flexDirection: 'row', alignItems: 'center', gap: space.sm, alignSelf: 'flex-start', minHeight: 40, borderRadius: radius.sm },
    shrink: { flexShrink: 1 },
    parts: { gap: 0 },
    part: { flexDirection: 'row', alignItems: 'center', gap: space.sm, minHeight: 40, borderRadius: radius.sm },
    partTitle: { flex: 1 },
    detail: { gap: space.sm, paddingBottom: space.md },
    edit: { gap: space.xs },
    sample: { borderRadius: radius.md, backgroundColor: color.raised, overflow: 'hidden' },
    sampleInside: { padding: space.md },
    sampleActions: { flexDirection: 'row', justifyContent: 'flex-end', gap: space.lg, paddingHorizontal: space.md, paddingBottom: space.sm },
    textButton: { paddingVertical: space.xs, borderRadius: radius.sm },
    editInside: { minWidth: '100%' },
    editLines: { flexGrow: 1, paddingVertical: space.sm },
    editLine: { paddingHorizontal: space.md },
    added: { backgroundColor: color.addedBg },
    removed: { backgroundColor: color.removedBg },
  }),
);
