import { ChevronRight, Copy } from 'lucide-react-native';
import { memo, useState, type ReactNode } from 'react';
import { StyleSheet, View } from 'react-native';
import { moment, took } from '../format/clock';
import type { ThreadKey } from '../gateway/protocol';
import { Markdown } from '../markdown/Markdown';
import { Pictures } from '../photos/Pictures';
import { themed } from '../theme/ThemeProvider';
import { radius, space, touchTarget } from '../theme/tokens';
import { useCopy } from '../ui/copy';
import { Dot } from '../ui/Dot';
import { Icon } from '../ui/Icon';
import { Spinner } from '../ui/Spinner';
import { Tap } from '../ui/Tap';
import { Text, type Tone } from '../ui/Text';
import type { ActionBlock, ActionStanding, AskBlock, Block, MessageBlock, ReportBlock, SubagentBlock } from './blocks';
import { WorkGroup } from './WorkGroup';

export type Opening = {
  onTask?: (number: number) => void;
  onThread?: (thread: ThreadKey, title: string) => void;
  onCall?: (call: string, title: string) => void;
  onAction?: (action: string) => void;
  onWaiting?: () => void;
};

const LONG_CHARS = 1_600;

function Clamped({ text, children }: { text: string; children: (shown: string) => ReactNode }) {
  const styles = useStyles();
  const [whole, setWhole] = useState(false);
  if (text.length <= LONG_CHARS) {
    return children(text);
  }
  return (
    <>
      {children(whole ? text : `${text.slice(0, LONG_CHARS).trimEnd()}…`)}
      <Tap label={whole ? 'Show less' : 'Show more'} hitSlop={8} onPress={() => setWhole(!whole)} style={styles.textButton}>
        <Text kind="smallStrong" tone="muted">
          {whole ? 'Show less' : 'Show more'}
        </Text>
      </Tap>
    </>
  );
}

function CopyAndTime({ text, at, mine = false }: { text: string; at: number; mine?: boolean }) {
  const styles = useStyles();
  const copy = useCopy();
  return (
    <View style={[styles.foot, mine && styles.footMine]}>
      {text === '' ? null : (
        <Tap label="Copy message" hitSlop={8} onPress={() => copy(text)} style={styles.copy}>
          <Icon of={Copy} size={14} tone="dim" />
        </Tap>
      )}
      <Text kind="small" tone="dim">
        {moment(at, Date.now())}
      </Text>
    </View>
  );
}

function Mine({ block, project }: { block: MessageBlock; project: string }) {
  const styles = useStyles();
  return (
    <View style={styles.mine}>
      {block.pictures.length === 0 ? null : <Pictures project={project} pictures={block.pictures} />}
      {block.text === '' ? null : (
        <View style={styles.bubble}>
          <Clamped text={block.text}>{(shown) => <Text selectable>{shown}</Text>}</Clamped>
        </View>
      )}
      {block.running ? (
        <Text kind="small" tone="dim" style={styles.sending}>
          Sending
        </Text>
      ) : (
        <CopyAndTime text={block.text} at={block.at} mine />
      )}
    </View>
  );
}

function Said({ block, named, opening, children }: { block: MessageBlock; named: boolean; opening: Opening; children?: ReactNode }) {
  const styles = useStyles();
  const name = block.from === 'x100' ? 'x100' : named ? block.author : null;
  return (
    <View style={styles.said}>
      {name === null ? null : (
        <Text kind="smallStrong" tone="muted">
          {name}
        </Text>
      )}
      <Markdown text={block.text} onTask={opening.onTask} />
      {children}
      {block.message === null ? null : <CopyAndTime text={block.text} at={block.at} />}
    </View>
  );
}

function Report({ block, opening }: { block: ReportBlock; opening: Opening }) {
  const styles = useStyles();
  return (
    <View style={styles.card}>
      <Text kind="row" tone={block.completed ? 'text' : 'error'}>
        {`${block.author ?? 'Agent'} ${block.completed ? 'finished' : 'could not finish'}`}
      </Text>
      <Clamped text={block.text}>{(shown) => <Markdown text={shown} onTask={opening.onTask} />}</Clamped>
      <CopyAndTime text={block.text} at={block.at} />
    </View>
  );
}

const STANDINGS: Record<ActionStanding, { word: string; tone: Tone }> = {
  waiting: { word: 'Waiting on you', tone: 'ask' },
  approved: { word: 'Approved', tone: 'dim' },
  denied: { word: 'Denied', tone: 'dim' },
  failed: { word: 'Failed', tone: 'error' },
  done: { word: 'Done', tone: 'dim' },
};

function Action({ block, opening }: { block: ActionBlock; opening: Opening }) {
  const styles = useStyles();
  const { word, tone } = STANDINGS[block.standing];
  const open = block.standing === 'waiting' ? opening.onAction : undefined;
  const inside = (
    <>
      <View style={styles.grow}>
        <Text kind="row" numberOfLines={3}>
          {block.text}
        </Text>
        <Text kind="small" tone={tone}>
          {word}
        </Text>
        {block.error === null ? null : (
          <Text kind="small" tone="error" numberOfLines={4}>
            {block.error}
          </Text>
        )}
      </View>
      {open === undefined ? null : <Icon of={ChevronRight} size={18} tone="dim" />}
    </>
  );
  return open === undefined ? (
    <View style={[styles.card, styles.across]}>{inside}</View>
  ) : (
    <Tap label={`${block.text}, ${word}`} onPress={() => open(block.action)} style={[styles.card, styles.across]}>
      {inside}
    </Tap>
  );
}

function Subagent({ block, opening }: { block: SubagentBlock; opening: Opening }) {
  const styles = useStyles();
  const { to } = block;
  const open = () => (to === null ? opening.onCall?.(block.call, block.title) : opening.onThread?.(to, block.title));
  const state = block.state === 'running' ? null : block.state === 'failed' ? 'Failed' : block.until === null ? null : took(block.until - block.at);
  return (
    <Tap label={block.title} onPress={open} style={[styles.card, styles.across, styles.slim]}>
      {block.state === 'running' ? <Spinner size={13} tone="muted" /> : <Dot tone={block.state === 'failed' ? 'error' : 'dim'} />}
      <View style={styles.grow}>
        <Text kind="row" numberOfLines={2}>
          {block.title}
        </Text>
        <Text kind="small" tone="dim" numberOfLines={1}>
          {block.type ?? 'Subagent'}
        </Text>
      </View>
      {state === null ? null : (
        <Text kind="small" tone={block.state === 'failed' ? 'error' : 'dim'}>
          {state}
        </Text>
      )}
      <Icon of={ChevronRight} size={18} tone="dim" />
    </Tap>
  );
}

function Ask({ block, opening }: { block: AskBlock; opening: Opening }) {
  const styles = useStyles();
  return (
    <View style={styles.card}>
      <Clamped text={block.text}>{(shown) => <Markdown text={shown} onTask={opening.onTask} />}</Clamped>
      <CopyAndTime text={block.text} at={block.at} />
    </View>
  );
}

function Given({ text }: { text: string }) {
  const styles = useStyles();
  const [open, setOpen] = useState(false);
  return (
    <View>
      <Tap label="Input" expanded={open} onPress={() => setOpen(!open)} style={styles.given}>
        <Text kind="small" tone="dim">
          Input
        </Text>
        <Text kind="small" tone="dim" numberOfLines={1} style={styles.grow}>
          {open ? '' : text.trim().split('\n')[0]}
        </Text>
      </Tap>
      {open ? (
        <View style={styles.card}>
          <Clamped text={text}>{(shown) => <Markdown text={shown} tone="muted" />}</Clamped>
        </View>
      ) : null}
    </View>
  );
}

type Props = { block: Block; project: string; opening: Opening; named?: boolean; children?: ReactNode };

export const BlockView = memo(function BlockView({ block, project, opening, named = false, children }: Props) {
  const styles = useStyles();
  switch (block.kind) {
    case 'message':
      return block.from === 'you' ? (
        <Mine block={block} project={project} />
      ) : (
        <Said block={block} named={named} opening={opening}>
          {children}
        </Said>
      );
    case 'work':
      return <WorkGroup block={block} />;
    case 'subagent':
      return <Subagent block={block} opening={opening} />;
    case 'action':
      return <Action block={block} opening={opening} />;
    case 'report':
      return <Report block={block} opening={opening} />;
    case 'ask':
      return <Ask block={block} opening={opening} />;
    case 'given':
      return <Given text={block.text} />;
    case 'need':
      return (
        <Tap label="Waiting on you" onPress={() => opening.onWaiting?.()} style={[styles.card, styles.across, styles.slim]}>
          <Dot tone="ask" />
          <Text kind="row" style={styles.grow}>
            Waiting on you
          </Text>
          <Icon of={ChevronRight} size={18} tone="dim" />
        </Tap>
      );
    case 'line':
      return (
        <Text kind="small" tone={block.tone} selectable>
          {block.text}
        </Text>
      );
  }
});

const useStyles = themed(({ color }) =>
  StyleSheet.create({
    mine: { alignSelf: 'flex-end', maxWidth: '86%', gap: space.xs },
    bubble: { alignSelf: 'flex-end', paddingHorizontal: space.lg, paddingVertical: 10, borderRadius: radius.lg, backgroundColor: color.mine },
    said: { gap: space.sm },
    foot: { flexDirection: 'row', alignItems: 'center', gap: space.xs },
    sending: { alignSelf: 'flex-end' },
    footMine: { justifyContent: 'flex-end' },
    copy: { width: 28, height: 28, marginLeft: -7, alignItems: 'center', justifyContent: 'center', borderRadius: radius.pill },
    card: { gap: space.sm, padding: space.lg, borderRadius: radius.lg, backgroundColor: color.raised },
    across: { flexDirection: 'row', alignItems: 'center', gap: space.md },
    slim: { minHeight: touchTarget, paddingVertical: space.md },
    grow: { flex: 1 },
    given: { flexDirection: 'row', alignItems: 'center', gap: space.sm, minHeight: 36, borderRadius: radius.sm },
    textButton: { alignSelf: 'flex-start', paddingVertical: space.xs, borderRadius: radius.sm },
  }),
);
