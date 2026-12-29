import { ChartNoAxesColumn, Ellipsis, FileText, GitCommitHorizontal, ListChecks, Pause, Play, Plus, Users } from 'lucide-react-native';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { addressed, type Aim } from '../chat/aim';
import { keepDraft, useKeepLead, useKeptChat, type KeptChat } from '../chat/kept';
import { Composer } from '../chat/Composer';
import { conversationOf, sameTarget } from '../chat/lead';
import { QuestionCard } from '../chat/QuestionCard';
import { useAim } from '../chat/useAim';
import { useLeadChat } from '../chat/useLeadChat';
import type { ChatPick, ChatTarget, Conversation } from '../gateway/protocol';
import { useLink, useProject } from '../link/LinkProvider';
import { useGo, type ScreenProps } from '../navigation/routes';
import type { Photo } from '../photos/pick';
import { usePhotos } from '../photos/usePhotos';
import { WaitingBar } from '../project/WaitingBar';
import { useDo } from '../project/useDo';
import type { Block } from '../thread/blocks';
import { BlockList } from '../thread/BlockList';
import { BlockView, type Opening } from '../thread/BlockView';
import { LiveRow } from '../thread/LiveRow';
import { Choice } from '../ui/Choice';
import { ButtonPill, Header } from '../ui/Header';
import { Empty, Problem } from '../ui/Notice';
import { Screen } from '../ui/Screen';
import { Sheet } from '../ui/Sheet';
import { ChatSkeleton } from '../ui/Skeleton';
import { Typing } from '../ui/Typing';
import { ConnectionLine } from './ConnectionLine';

type Props = { project: string; target: ChatTarget; onTarget: (target: ChatTarget) => void };
type ChatProps = Props & { kept: KeptChat; message: string | undefined };

const UNNAMED = 'Project';
const FIRST_CONVERSATION = 'First conversation';

function titleOf({ target, title }: Conversation): string {
  return title === '' && target === 'primary' ? FIRST_CONVERSATION : title;
}

function ChatHead({ project, target, onTarget, conversations }: Props & { conversations: Conversation[] }) {
  const go = useGo();
  const listed = useProject(project);
  const { run } = useDo();
  const [sheet, setSheet] = useState<'conversations' | 'more' | null>(null);
  const paused = listed?.paused === true;
  const here = conversations.find((held) => sameTarget(held.target, target));
  const named = target === 'new' ? 'New conversation' : conversations.length > 1 && here !== undefined ? titleOf(here) : undefined;
  const close = () => setSheet(null);
  const show = (open: () => void) => () => {
    close();
    open();
  };
  return (
    <>
      <Header
        title={listed?.name ?? UNNAMED}
        line={paused ? 'Paused' : named}
        titleLabel="Conversations"
        onBack={() => go.goBack()}
        onTitle={() => setSheet('conversations')}
      >
        <ButtonPill
          buttons={[
            { label: 'Tasks', icon: ListChecks, onPress: () => go.navigate('Tasks', { project }) },
            { label: 'Agents', icon: Users, onPress: () => go.navigate('Agents', { project }) },
            { label: 'More', icon: Ellipsis, onPress: () => setSheet('more') },
          ]}
        />
      </Header>
      <Sheet open={sheet === 'conversations'} title="Conversations" onClose={close}>
        {conversations.map((held) => (
          <Choice
            key={JSON.stringify(held.target)}
            title={titleOf(held)}
            selected={sameTarget(held.target, target)}
            onPress={show(() => onTarget(held.target))}
          />
        ))}
        <Choice title="New conversation" icon={Plus} onPress={show(() => onTarget('new'))} />
      </Sheet>
      <Sheet open={sheet === 'more'} title={listed?.name ?? UNNAMED} onClose={close}>
        <Choice title="Changes" icon={GitCommitHorizontal} onPress={show(() => go.navigate('Changes', { project }))} />
        <Choice title="Specs" icon={FileText} onPress={show(() => go.navigate('Specs', { project }))} />
        <Choice title="Usage" icon={ChartNoAxesColumn} onPress={show(() => go.navigate('Usage', { project }))} />
        {paused ? (
          <Choice title="Resume" icon={Play} onPress={show(() => void run('projects.resume', { project }, 'Resumed'))} />
        ) : (
          <Choice title="Pause" icon={Pause} onPress={show(() => void run('projects.pause', { project }, 'Paused'))} />
        )}
      </Sheet>
    </>
  );
}

function Chat({ project, target, onTarget, kept, message }: ChatProps) {
  const go = useGo();
  const { client } = useLink();
  const chat = useLeadChat(project, target, kept.items, onTarget);
  const [draft, setDraft] = useState(kept.draft.text);
  const [chosen, setChosen] = useState<ChatPick | null>(null);
  const typed = useRef(kept.draft.text);
  const photos = usePhotos(project);
  const [asked, setAsked] = useState<string | null>(message ?? null);
  const drafting = draft !== '' || photos.list.length > 0;
  const { aim, next, pin, toLead, toQuestion } = useAim(chat.questions, asked, drafting, kept.draft.aim);
  useKeepLead(project, chat.said.items, chat.said.current);

  const { tasks, overview } = chat;
  useEffect(() => {
    if (message !== undefined && overview !== null) {
      setAsked(message);
      onTarget(conversationOf(overview, message));
    }
  }, [message, overview, onTarget]);
  const opening = useMemo<Opening>(
    () => ({
      onTask: (number) => {
        const task = tasks?.find((row) => row.number === number);
        if (task !== undefined) {
          go.navigate('Task', { project, task: task.task });
        }
      },
      onThread: (thread, title) => go.navigate('Thread', { project, thread, title }),
      onCall: (call, title) => {
        if (overview?.run != null) {
          go.navigate('Thread', { project, thread: { agent: overview.lead, run: overview.run, call }, title });
        }
      },
      onAction: (action) => go.navigate('WaitingEntry', { id: `${project}/held/${action}` }),
    }),
    [go, project, tasks, overview?.lead, overview?.run],
  );

  const open = new Set(chat.questions.map((question) => question.id));
  const answered = aim !== 'lead' && chat.answered.has(aim.question);
  const about =
    aim !== 'lead' && answered
      ? { line: 'Already answered. Sends as a new message.', onDrop: null, onAnswer: null }
      : aim !== 'lead'
        ? { line: `Answering ${aim.header}`, onDrop: toLead, onAnswer: null }
        : next !== undefined
          ? { line: `${next.question.header} is open`, onDrop: null, onAnswer: toQuestion }
          : null;

  useEffect(() => {
    if (draft !== '') {
      keepDraft(project, { text: draft, aim });
    }
  }, [project, draft, aim]);

  function turnTo(where: ChatTarget) {
    if (drafting) {
      pin('lead');
    }
    onTarget(where);
  }

  function change(text: string, at: Aim = aim) {
    typed.current = text;
    setDraft(text);
    keepDraft(project, { text, aim: at });
  }

  async function submit(body: string, attached: Photo[], inReplyTo: string | null): Promise<boolean> {
    const sent = await chat.send(body, attached, inReplyTo, chosen);
    if (sent) {
      setChosen(null);
    }
    return sent;
  }

  async function submitDraft() {
    const body = draft.trim();
    const attached = photos.take();
    change('');
    const { body: words, inReplyTo } = addressed(body, aim, chat.answered);
    if (!(await submit(words, attached, inReplyTo))) {
      change([body, typed.current].filter((text) => text !== '').join('\n'), aim);
      pin(aim);
      photos.giveBack(attached);
    }
  }

  const render = (block: Block) => (
    <BlockView block={block} opening={opening} project={project}>
      {block.kind === 'message' && block.question !== null && open.has(block.id) ? (
        <QuestionCard question={block.question} disabled={client === null} onChoose={(answer) => void submit(answer, [], block.message)} />
      ) : null}
    </BlockView>
  );

  return (
    <Screen>
      <ChatHead project={project} target={target} onTarget={turnTo} conversations={overview?.conversations ?? []} />
      <ConnectionLine />
      <Typing>
        {chat.failed ? (
          <Problem text="The chat did not load." onRetry={chat.reload} />
        ) : chat.ready ? (
          <BlockList
            key={JSON.stringify(target)}
            blocks={chat.blocks}
            earlier={chat.earlier}
            onEarlier={chat.loadEarlier}
            render={render}
            empty={<Empty text={target === 'new' ? 'Start a new conversation.' : 'No messages yet.'} />}
            live={
              chat.working ? (
                <LiveRow doing={chat.doing} since={chat.since} stopping={chat.stopping} onStop={client === null ? undefined : () => void chat.stop()} />
              ) : null
            }
          />
        ) : (
          <ChatSkeleton />
        )}
        <WaitingBar project={project} />
        <Composer
          draft={draft}
          placeholder={aim === 'lead' || answered ? 'Message the lead' : 'Your answer'}
          canSend={client !== null}
          problem={chat.problem}
          about={about}
          models={overview === null || overview.models.length === 0 ? null : { overview, pick: chosen ?? overview.pick ?? {}, onPick: setChosen }}
          photos={photos}
          onDraft={(text) => change(text)}
          onSend={() => void submitDraft()}
        />
      </Typing>
    </Screen>
  );
}

export function ChatScreen({ route, navigation }: ScreenProps<'Chat'>) {
  const { project, target = 'primary', message } = route.params;
  const kept = useKeptChat(project);
  const onTarget = useCallback((next: ChatTarget) => navigation.setParams({ target: next, message: undefined }), [navigation]);
  if (kept === null) {
    return (
      <Screen>
        <ChatHead project={project} target={target} onTarget={onTarget} conversations={[]} />
        <ChatSkeleton />
      </Screen>
    );
  }
  return <Chat key={project} project={project} target={target} onTarget={onTarget} kept={kept} message={message} />;
}
