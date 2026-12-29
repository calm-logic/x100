import { isRecord, oneLine, parsed, recordOf, textOf, type Fields } from '../format/values';

export type CallKind = 'change' | 'command' | 'read' | 'search' | 'x100' | 'other';
export type Edit = { path: string; lines: string[]; added: number; removed: number };

const KINDS = new Map<string, CallKind>([
  ...['Edit', 'Write', 'MultiEdit', 'NotebookEdit', 'apply_patch', 'applyPatch', 'str_replace_editor', 'str_replace_based_edit_tool', 'write_file', 'edit_file', 'fileChange', 'file_change', 'replace'].map((name) => [name, 'change'] as const),
  ...['command', 'Bash', 'shell', 'exec_command', 'local_shell', 'run_command', 'run_shell_command', 'commandExecution', 'command_execution', 'execute_command', 'BashOutput'].map((name) => [name, 'command'] as const),
  ...['Read', 'read_file', 'view_file', 'view_image', 'LS', 'list_dir', 'list_directory', 'readFile'].map((name) => [name, 'read'] as const),
  ...['Grep', 'Glob', 'grep_search', 'find_by_name', 'WebSearch', 'WebFetch', 'search_files', 'codebase_search'].map((name) => [name, 'search'] as const),
]);

const SPAWNS = new Set(['Agent', 'Task', 'spawn_agent', 'invoke_subagent']);
const PATH_KEYS = ['file_path', 'path', 'filePath', 'AbsolutePath', 'filename', 'file'];
const TELLING_KEYS = ['pattern', 'query', 'url', 'description', 'prompt', 'title', 'summary', 'note', 'body', 'message', 'task', 'to', 'on'];
const LINE_CHARS = 300;
const ID = /^[a-z]{3}_[0-9A-Z]{26}$/;

const X100_WORDS: Record<string, string> = {
  task: 'Updated a task',
  tasks: 'Read tasks',
  delegate: 'Delegated a task',
  report: 'Reported results',
  review: 'Reviewed work',
  comment: 'Commented on a task',
  message: 'Sent a message',
  send: 'Sent a message',
  ask: 'Asked a question',
  wait: 'Waited for updates',
  progress: 'Updated progress',
  schedule: 'Scheduled work',
  record_evidence: 'Recorded the work',
  add_evidence: 'Attached evidence',
  add_file: 'Attached a file',
  search_log: 'Searched the log',
  read_log: 'Read the log',
  thread: 'Read a thread',
  read_merge_request: 'Read a merge request',
  merge_request: 'Read a merge request',
  request_access: 'Asked for access',
  start_process: 'Started a process',
  stop_process: 'Stopped a process',
  set_preview: 'Set the preview',
  load_skill: 'Loaded a skill',
  deploy: 'Deployed',
};

export function isX100(name: string): boolean {
  return /^mcp_{1,2}x100_{1,2}/.test(name);
}

export function shortName(name: string): string {
  return isX100(name) ? name.replace(/^mcp_{1,2}x100_{1,2}/, '') : (name.split('__').at(-1) ?? name);
}

export function spawns(name: string): boolean {
  return SPAWNS.has(shortName(name));
}

export function kindOf(name: string): CallKind {
  return isX100(name) ? 'x100' : (KINDS.get(shortName(name)) ?? 'other');
}

export function commandOf(input: unknown): string | null {
  const fields = recordOf(input);
  const given = fields.command ?? fields.cmd;
  if (typeof given === 'string') {
    return given;
  }
  if (!Array.isArray(given)) {
    return null;
  }
  const words = given.filter((word) => typeof word === 'string');
  const [shell = '', flag = '', script] = words;
  return words.length === 3 && shell.endsWith('sh') && /^-\w*c$/.test(flag) ? (script ?? null) : words.join(' ');
}

function pathOf(input: Fields): string | null {
  const key = PATH_KEYS.find((name) => typeof input[name] === 'string');
  return key === undefined ? null : textOf(input[key]);
}

function telling(input: Fields): string | null {
  const key = TELLING_KEYS.find((name) => typeof input[name] === 'string' && input[name] !== '' && !ID.test(textOf(input[name])));
  if (key !== undefined) {
    return textOf(input[key]);
  }
  for (const value of Object.values(input)) {
    const inner = isRecord(value) ? telling(value) : null;
    if (inner !== null) {
      return inner;
    }
  }
  return null;
}

export function callTitle(name: string, input: unknown): string {
  const kind = kindOf(name);
  const command = kind === 'command' ? commandOf(input) : null;
  if (command !== null) {
    return oneLine(command, LINE_CHARS);
  }
  const fields = recordOf(input);
  const about = (kind === 'x100' ? null : pathOf(fields)) ?? telling(fields);
  const short = shortName(name);
  const verb = kind === 'x100' ? ('raise' in fields ? 'Opened a task' : (X100_WORDS[short] ?? short.replaceAll('_', ' '))) : short;
  return about === null ? verb : `${verb} ${oneLine(about, LINE_CHARS)}`;
}

const DOING: Record<CallKind, string> = {
  change: 'Editing files',
  command: 'Running a command',
  read: 'Reading a file',
  search: 'Searching',
  x100: 'Working in x100',
  other: 'Working',
};

const SKIPPED_WORD = /^(env|sudo|exec|command|cd|bash|sh|zsh)$|=|^-/;

export function doing(name: string, input: unknown): string {
  const kind = kindOf(name);
  if (shortName(name) === 'wait') {
    return 'Waiting for updates';
  }
  const last = (commandOf(input) ?? '').split(/&&|;|\|\|/).map((part) => part.trim()).filter((part) => !part.startsWith('cd '));
  const program = last[0]?.split(/\s+/).find((word) => !SKIPPED_WORD.test(word));
  if (kind === 'command' && program !== undefined && program !== '') {
    return `Running ${program.split('/').at(-1)}`;
  }
  if (kind === 'x100') {
    return callTitle(name, null);
  }
  return DOING[kind];
}

function readable(value: unknown, depth: number): string {
  const indent = '  '.repeat(depth);
  if (Array.isArray(value)) {
    return value.map((item) => `\n${indent}- ${readable(item, depth + 1).trimStart()}`).join('');
  }
  if (isRecord(value)) {
    return Object.entries(value)
      .map(([key, held]) => `\n${indent}${key.replaceAll('_', ' ')}: ${readable(held, depth + 1)}`)
      .join('');
  }
  return typeof value === 'string' ? value : JSON.stringify(value);
}

export function callInput(name: string, input: unknown): string {
  const command = kindOf(name) === 'command' ? commandOf(input) : null;
  if (command !== null) {
    return command;
  }
  return input === null || input === undefined ? '' : readable(input, 0).trimStart();
}

export function callOutput(name: string, output: string): string {
  const held = isX100(name) ? parsed(output) : null;
  return isRecord(held) || Array.isArray(held) ? readable(held, 0).trimStart() : output;
}

function editOf(path: string, text: string): Edit {
  const lines = text.split('\n');
  return {
    path,
    lines,
    added: lines.filter((line) => line.startsWith('+') && !line.startsWith('+++')).length,
    removed: lines.filter((line) => line.startsWith('-') && !line.startsWith('---')).length,
  };
}

function prefixed(prefix: string, text: string): string[] {
  return text === '' ? [] : text.split('\n').map((line) => prefix + line);
}

function patchOf(change: Fields): string {
  if (typeof change.diff === 'string') {
    const kind = isRecord(change.kind) ? change.kind.type : change.kind;
    const prefix = kind === 'add' ? '+' : kind === 'delete' ? '-' : null;
    return prefix === null ? change.diff : prefixed(prefix, change.diff).join('\n');
  }
  if (Array.isArray(change.edits)) {
    return change.edits.filter(isRecord).map(patchOf).join('\n');
  }
  const before = textOf(change.old_string ?? change.old_str ?? change.oldText);
  const after = textOf(change.new_string ?? change.new_str ?? change.content ?? change.newText);
  return [...prefixed('-', before), ...prefixed('+', after)].join('\n');
}

function patchedFiles(text: string): Edit[] {
  return text.split('*** ').flatMap((section) => {
    const end = section.indexOf('\n');
    const path = section.slice(0, end).split(' File: ')[1];
    return end < 0 || path === undefined ? [] : [editOf(path, section.slice(end + 1).trimEnd())];
  });
}

export function editsOf(name: string, input: unknown): Edit[] {
  if (kindOf(name) !== 'change') {
    return [];
  }
  const fields = recordOf(input);
  const changes = Array.isArray(input) ? input : fields.changes;
  if (Array.isArray(changes)) {
    return changes.filter(isRecord).flatMap((change) => {
      const path = pathOf(change);
      return path === null ? [] : [editOf(path, patchOf(change))];
    });
  }
  const path = pathOf(fields);
  if (path !== null) {
    return [editOf(path, patchOf(fields))];
  }
  return patchedFiles(textOf(fields.patch) || textOf(fields.input) || textOf(input));
}
