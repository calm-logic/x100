import { Files, WrapText } from 'lucide-react-native';
import { useRef, useState, type ReactNode } from 'react';
import { StyleSheet, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { DiffView, type DiffHandle, type OnLine } from '../diff/DiffView';
import { useDiff, type Diff } from '../diff/useDiff';
import { moment } from '../format/clock';
import { counted } from '../format/values';
import { callMethod } from '../gateway/methods';
import type { DiffLine, DiffPage } from '../gateway/protocol';
import { Markdown } from '../markdown/Markdown';
import type { ScreenProps } from '../navigation/routes';
import { useDo } from '../project/useDo';
import { useSettings } from '../settings/SettingsProvider';
import { space } from '../theme/tokens';
import { Button } from '../ui/Button';
import { Choice } from '../ui/Choice';
import { Field } from '../ui/Field';
import { ButtonPill, Header } from '../ui/Header';
import { LineCounts } from '../ui/LineCounts';
import { Problem } from '../ui/Notice';
import { Screen } from '../ui/Screen';
import { Sheet } from '../ui/Sheet';
import { ChatSkeleton } from '../ui/Skeleton';
import { Text } from '../ui/Text';
import { ConnectionLine } from './ConnectionLine';

type Total = { files: number; added: number; removed: number };
type Props<P extends DiffPage> = { title: string; diff: Diff<P>; total: Total; words: ReactNode; onBack: () => void; onLine?: OnLine; children?: ReactNode };

function DiffScreen<P extends DiffPage>({ title, diff, total, words, onBack, onLine, children }: Props<P>) {
  const { bottom } = useSafeAreaInsets();
  const { settings, change } = useSettings();
  const [listing, setListing] = useState(false);
  const view = useRef<DiffHandle>(null);
  return (
    <Screen>
      <Header title={title} line={counted(total.files, 'file')} onBack={onBack}>
        <ButtonPill
          buttons={[
            { label: settings.wrapCode ? 'Do not wrap lines' : 'Wrap lines', icon: WrapText, onPress: () => change({ wrapCode: !settings.wrapCode }) },
            { label: 'Files', icon: Files, onPress: () => setListing(true) },
          ]}
        />
      </Header>
      <ConnectionLine />
      {diff.first !== null ? (
        <DiffView
          ref={view}
          files={diff.files}
          more={diff.more}
          onMore={diff.loadMore}
          onLine={onLine}
          room={bottom + space.xl}
          head={
            <View style={styles.head}>
              {words}
              <LineCounts added={total.added} removed={total.removed} />
            </View>
          }
        />
      ) : diff.problem !== null ? (
        <Problem text={diff.problem} onRetry={diff.reload} />
      ) : (
        <ChatSkeleton />
      )}
      <Sheet open={listing} title="Files" line={diff.more ? `${diff.files.length} of ${total.files} loaded. Scroll down for the rest.` : undefined} onClose={() => setListing(false)}>
        {diff.files.map(({ file }) => (
          <Choice
            key={file.path}
            title={file.path.split('/').at(-1) ?? file.path}
            line={file.path}
            onPress={() => {
              setListing(false);
              view.current?.showFile(file.path);
            }}
          />
        ))}
      </Sheet>
      {children}
    </Screen>
  );
}

function totalOf(first: DiffPage | null): Total {
  return (first?.changed ?? []).reduce(
    (sum, { added, removed }) => ({ files: sum.files + 1, added: sum.added + (added ?? 0), removed: sum.removed + (removed ?? 0) }),
    { files: 0, added: 0, removed: 0 },
  );
}

export function CommitScreen({ route, navigation }: ScreenProps<'Commit'>) {
  const { project, commit } = route.params;
  const diff = useDiff(`${project}/${commit}`, (client, page) => callMethod(client, 'git.commit', { project, commit, page }));
  const first = diff.first;
  const message = first?.message.trim() ?? '';
  const rest = message.split('\n').slice(1).join('\n').trim();
  return (
    <DiffScreen
      title={commit.slice(0, 9)}
      diff={diff}
      total={first?.total ?? { files: 0, added: 0, removed: 0 }}
      onBack={() => navigation.goBack()}
      words={
        first === null ? null : (
          <>
            <Text kind="title" selectable>
              {first.commit.subject}
            </Text>
            <Text kind="small" tone="dim">
              {`${first.commit.author}, ${moment(first.commit.at, Date.now())}`}
            </Text>
            {rest === '' ? null : <Markdown text={rest} tone="muted" />}
          </>
        )
      }
    />
  );
}

type At = { path: string; line: DiffLine };

export function MergeScreen({ route, navigation }: ScreenProps<'Merge'>) {
  const { project, task } = route.params;
  const diff = useDiff(`${project}/${task}`, (client, page) => callMethod(client, 'merges.diff', { project, task, page }));
  const { run, busy, ready } = useDo();
  const [at, setAt] = useState<At | null>(null);
  const [open, setOpen] = useState(false);
  const [body, setBody] = useState('');
  const commit = diff.first?.commit;

  async function post() {
    const number = at?.line.kind === 'removed' ? at.line.old : at?.line.new;
    if (at === null || commit === undefined || number === null || number === undefined) {
      return;
    }
    const where = { file: at.path, line: number, commit, ...(at.line.kind === 'removed' ? { removed: true } : {}) };
    if ((await run('comments.post', { project, on: task, body: body.trim(), at: where }, 'Comment sent')) !== null) {
      setOpen(false);
      setBody('');
    }
  }

  return (
    <DiffScreen
      title="Changes"
      diff={diff}
      total={totalOf(diff.first)}
      onBack={() => navigation.goBack()}
      words={
        <Text kind="small" tone="dim">
          Tap a line to comment on it.
        </Text>
      }
      onLine={(path, line) => {
        setAt({ path, line });
        setOpen(true);
      }}
    >
      <Sheet open={open} title={at === null ? '' : `Line ${at.line.new ?? at.line.old}`} line={at?.path} onClose={() => setOpen(false)}>
        <View style={styles.comment}>
          <Text kind="code" tone="muted" numberOfLines={4}>
            {at?.line.text.trim()}
          </Text>
          <Field label="Comment" tall autoFocus value={body} onChangeText={setBody} editable={!busy} maxLength={8000} />
          <Button label="Send comment" look="filled" busy={busy} disabled={!ready || body.trim() === ''} onPress={() => void post()} />
        </View>
      </Sheet>
    </DiffScreen>
  );
}

const styles = StyleSheet.create({
  head: { gap: space.sm, paddingHorizontal: space.lg, paddingBottom: space.md },
  comment: { gap: space.lg, paddingHorizontal: space.sm },
});
