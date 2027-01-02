export const PROTOCOL_VERSION = 3;

export const PARSE_ERROR_CODE = -32700;
export const INVALID_REQUEST_CODE = -32600;
export const METHOD_NOT_FOUND_CODE = -32601;
export const INVALID_PARAMS_CODE = -32602;
export const UNSUPPORTED_PROTOCOL_CODE = -32000;
export const REFUSED_CODE = -32001;
export const WRONG_STATE_CODE = -32002;

export type RpcErrorBody = { code: number; message: string; data?: unknown };

export type Hello = { build: string; client: string; protocol: number; replace_if_idle: boolean };
export type Welcome = { build: string; pid: number; protocol: number; replacing: boolean };

export type PairingOffer = { secret: string; expires_at: number };
export type RedeemPairing = { secret: string; name: string; key: string };

export type ChallengeRequest = { key: string };
export type ChallengeIssued = { challenge: string };
export type ChallengeProof = { key: string; signature: string };

export type Project = {
  agents: number;
  archived: boolean;
  dir: string;
  live: boolean;
  name: string;
  project: string;
  paused?: boolean;
  waiting?: number;
  last?: LastSaid;
};
export type LastSaid = { at: number; by_builder: boolean; text: string };

export type RepositoryProvider = 'github' | 'gitlab';
export type ProjectSource = { kind: 'new'; name: string } | { kind: 'repository'; provider: RepositoryProvider; owner: string; repo: string };
export type CreateProject = { source: ProjectSource; settings: null };
export type ProjectCreated = { project: string };
export type ProjectList = { projects: Project[] };

export type WaitingItem = {
  project: string;
  name: string | null;
  waiting: { kind: string | Record<string, Record<string, unknown>>; since: number };
  label: string;
  title: string;
  detail: string | null;
  why: string | null;
  risk?: string;
  asks_for_a_path: boolean;
  cut: boolean;
};
export type WaitingList = { waiting: WaitingItem[] };
export type DecideAction = { project: string; action: string; decision: 'approved' | 'denied' };
export type OfTask = { project: string; task: string };
export type OfProject = { project: string };

export type ComputerInfo = { computer: string; name: string; gateway: string; fingerprint: string; reachable: boolean };
export type ComputerList = { name: string; computers: ComputerInfo[] };

export const LEAD_THREAD = 'lead';

export type ThreadKey = { agent: string; run: string; call?: string };
export type ThreadAddress = string | ThreadKey;

export type ThreadItem = {
  item_id: string;
  position: number;
  at: number;
  after?: number;
  author?: string;
  streaming?: boolean;
  body: { type: string } & Record<string, unknown>;
};
export type ThreadState = 'running' | 'idle' | 'ended' | 'failed' | 'unknown';
export type ThreadInfo = {
  key: ThreadKey;
  state: ThreadState;
  entries: number;
  task?: string;
  model?: string;
  effort?: Effort;
  started?: number;
  ended?: number;
  kind?: string;
  description?: string;
};
export type ReadThread = { project: string; thread: ThreadAddress; after?: number; limit: number };
export type ThreadPage = { info?: ThreadInfo | null; slice: { rows: ThreadItem[]; cursor?: number; more: boolean } };
export type SubscribeThread = { project: string; thread: ThreadAddress; after?: number; refresh?: number[] };
export type ThreadSubscribed = { subscription: number; info?: ThreadInfo | null; refreshed?: ThreadItem[] };
export type ThreadNotice = { subscription: number; rows: ThreadItem[]; cursor?: number };
export type Unsubscribe = { subscription: number };
export type SubscriptionClosed = { subscription: number; because: string };

export type Effort = 'low' | 'medium' | 'high' | 'max';
export type ChatPick = { model?: string; effort?: Effort; fix_subagents?: boolean };
export type ChatTarget = 'primary' | 'new' | { thread: string };
export type Conversation = { target: ChatTarget; title: string };
export type OfferedModel = { provider: string; provider_label: string; model: string; label: string; short_label: string; efforts: Effort[] };
export type RunPhase = 'opened' | 'working' | 'waiting' | 'warm' | 'ended' | 'failed';
export type ChatOverview = {
  lead: string;
  run: string | null;
  phase: RunPhase | null;
  pick: ChatPick | null;
  models: OfferedModel[];
  efforts: Effort[];
  conversations: Conversation[];
  messages: [string, string][];
  turns: [number, string | null][];
  narration: [number, boolean][];
  held_back: number[];
};

export type SendChat = { project: string; body: string; attachments: string[]; in_reply_to: string | null; target?: ChatTarget; pick?: ChatPick };
export type FileRef = { id: string; name: string; media_type: string; size: number };
export type UploadImagePart = { project: string; name: string; size: number; offset: number; data: string };
export type ImagePartTaken = { file: FileRef | null };
export type ReadFile = { project: string; file: string };
export type FileContent = { file: FileRef; data: string };
export type ChatSent = { message: string; granted: string[] };

export type TaskStatus = 'cancelled' | 'open' | 'pending' | 'in_progress' | 'in_review' | 'done';
export type Priority = 'later' | 'normal' | 'urgent';
export type TaskRow = {
  task: string;
  number: number;
  title: string;
  level: 'epic' | 'story' | 'task';
  parent: string | null;
  status: TaskStatus;
  state: string;
  live: boolean;
  priority: Priority;
  conversation: string | null;
  assignee: string | null;
  assignee_name: string | null;
  opened: number;
  done: number | null;
  note: string | null;
  needs_you: number;
  comments: number;
};
export type TaskEdit = { task: string; priority?: Priority; state?: 'cancel' | 'reopen'; reason?: string };
export type TaskEdited = { task: string } | { code: string; reason: string };

export type RunRow = {
  run: { id: string; agent: string; purpose: 'lead' | 'work' | 'review'; task?: string; parent?: string; continues?: string };
  name: string;
  title: string;
  phase: RunPhase;
  lease: { model: string; effort: Effort } | null;
  opened: number;
  active: number;
  ended: number | null;
};

export type FileStatus = 'added' | 'modified' | 'deleted' | 'renamed';
export type Changed = { path: string; old_path: string | null; status: FileStatus; added: number | null; removed: number | null; page: number };
export type DiffLine = { kind: 'context' | 'added' | 'removed'; old: number | null; new: number | null; text: string };
export type Hunk = { old_start: number; new_start: number; header: string; lines: DiffLine[] };
export type FileBody = { hunks: Hunk[] } | { too_large: { lines: number } } | { generated: { lines: number } } | 'binary' | 'credentials' | 'nothing';
export type FileDiff = { path: string; old_path: string | null; status: FileStatus; body: FileBody };
export type DiffPage = { base: string | null; changed: Changed[]; files: FileDiff[]; page: number; pages: number };
export type MergeDiff = DiffPage & { task: string; commit: string };
export type Commit = { commit: string; parents: string[]; author: string; at: number; subject: string };
export type CommitDiff = DiffPage & { commit: Commit; message: string; total: { files: number; added: number; removed: number } };
export type History = { head: string; commits: Commit[]; skip: number; more: boolean };

export type LineRef = { file: string; line: number; commit: string; removed?: boolean };
export type PostComment = { project: string; on: string; body: string; in_reply_to?: string; at?: LineRef };

export type SpecHeading = { level: number; text: string; anchor: string; tasks: string[] };
export type SpecFile = { path: string; headings: SpecHeading[] };
export type SpecList = { commit: string; dir: string; files: SpecFile[] };
export type SpecText = { commit: string; path: string; text: string };

export type ToolRow = { name: string; calls: number; result_tokens: number; carried_tokens: number; trimmed: number };
export type ToolUsage = { by_tool: ToolRow[]; by_program: ToolRow[]; input_tokens: number; total: ToolRow };

export type Empty = Record<string, never>;

export type Methods = {
  hello: { params: Hello; result: Welcome };
  'gateway.pair': { params: Empty; result: PairingOffer };
  'pair.redeem': { params: RedeemPairing; result: Empty };
  'auth.challenge': { params: ChallengeRequest; result: ChallengeIssued };
  'auth.prove': { params: ChallengeProof; result: Empty };
  'projects.list': { params: Empty; result: ProjectList };
  'computers.list': { params: Empty; result: ComputerList };
  'waiting.list': { params: Empty; result: WaitingList };
  'actions.decide': { params: DecideAction; result: Empty };
  'merges.send_back': { params: OfTask & { note: string }; result: Empty };
  'merges.check_again': { params: OfTask; result: Empty };
  'projects.resume': { params: OfProject; result: Empty };
  'projects.pause': { params: OfProject; result: Empty };
  'projects.stop': { params: OfProject & { target: { task: string } | { agent: string } }; result: Empty };
  'projects.create': { params: CreateProject; result: ProjectCreated };
  'chat.overview': { params: OfProject; result: ChatOverview };
  'tasks.list': { params: OfProject; result: { tasks: TaskRow[] } };
  'tasks.update': { params: OfProject & { items: TaskEdit[] }; result: TaskEdited[] };
  'runs.list': { params: OfProject; result: { runs: RunRow[] } };
  'agents.interrupt_turn': { params: OfProject & { agent: string }; result: Empty };
  'comments.post': { params: PostComment; result: { comment: string } };
  'merges.diff': { params: OfTask & { page: number }; result: MergeDiff };
  'git.history': { params: OfProject & { head: string | null; skip: number }; result: History };
  'git.commit': { params: OfProject & { commit: string; page: number }; result: CommitDiff };
  'specs.list': { params: OfProject; result: SpecList };
  'specs.read': { params: OfProject & { path: string }; result: SpecText };
  'usage.tools': { params: OfProject; result: ToolUsage };
  'threads.read': { params: ReadThread; result: ThreadPage };
  'threads.subscribe': { params: SubscribeThread; result: ThreadSubscribed };
  unsubscribe: { params: Unsubscribe; result: Empty };
  'chat.send': { params: SendChat; result: ChatSent };
  'files.upload_image_part': { params: UploadImagePart; result: ImagePartTaken };
  'files.read': { params: ReadFile; result: FileContent };
};

export type MethodName = keyof Methods;
export type Params<M extends MethodName> = Methods[M]['params'];
export type Result<M extends MethodName> = Methods[M]['result'];
