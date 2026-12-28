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
};
export type ProjectList = { projects: Project[] };

export type WaitingItem = {
  project: string;
  name: string | null;
  waiting: { kind: string | Record<string, Record<string, unknown>>; since: number };
  label: string;
  title: string;
  detail: string | null;
  why: string | null;
  asks_for_a_path: boolean;
  cut: boolean;
};
export type WaitingList = { waiting: WaitingItem[] };
export type DecideAction = { project: string; action: string; decision: 'approved' | 'denied' };
export type OfTask = { project: string; task: string };
export type OfProject = { project: string };

export const LEAD_THREAD = 'lead';

export type ThreadItem = {
  item_id: string;
  position: number;
  at: number;
  streaming?: boolean;
  body: { type: string } & Record<string, unknown>;
};
export type ReadThread = { project: string; thread: string; after?: number; limit: number };
export type ThreadPage = { slice: { rows: ThreadItem[]; cursor?: number; more: boolean } };
export type SubscribeThread = { project: string; thread: string; after?: number; refresh?: number[] };
export type ThreadSubscribed = { subscription: number; refreshed?: ThreadItem[] };
export type ThreadNotice = { subscription: number; rows: ThreadItem[]; cursor?: number };
export type Unsubscribe = { subscription: number };
export type SubscriptionClosed = { subscription: number; because: string };

export type SendChat = { project: string; body: string; attachments: string[]; in_reply_to: string | null };
export type ChatSent = { message: string; granted: string[] };

export type Empty = Record<string, never>;

export type Methods = {
  hello: { params: Hello; result: Welcome };
  'gateway.pair': { params: Empty; result: PairingOffer };
  'pair.redeem': { params: RedeemPairing; result: Empty };
  'auth.challenge': { params: ChallengeRequest; result: ChallengeIssued };
  'auth.prove': { params: ChallengeProof; result: Empty };
  'projects.list': { params: Empty; result: ProjectList };
  'waiting.list': { params: Empty; result: WaitingList };
  'actions.decide': { params: DecideAction; result: Empty };
  'merges.send_back': { params: OfTask & { note: string }; result: Empty };
  'merges.check_again': { params: OfTask; result: Empty };
  'projects.resume': { params: OfProject; result: Empty };
  'threads.read': { params: ReadThread; result: ThreadPage };
  'threads.subscribe': { params: SubscribeThread; result: ThreadSubscribed };
  unsubscribe: { params: Unsubscribe; result: Empty };
  'chat.send': { params: SendChat; result: ChatSent };
};

export type MethodName = keyof Methods;
export type Params<M extends MethodName> = Methods[M]['params'];
export type Result<M extends MethodName> = Methods[M]['result'];
