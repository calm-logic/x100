import { common, createLowlight } from 'lowlight';
import type { Syntax } from '../theme/palette';

export type Piece = { text: string; kind: keyof Syntax | null };

type Node = { type: string; value?: string; children?: Node[]; properties?: { className?: unknown } };

const MOST_CHARS = 20_000;
const lowlight = createLowlight(common);

const KINDS: [RegExp, keyof Syntax][] = [
  [/comment|quote|meta/, 'comment'],
  [/keyword|selector-tag|tag|operator|deletion/, 'keyword'],
  [/string|regexp|addition|symbol|bullet/, 'string'],
  [/number|literal/, 'number'],
  [/title|section|name|selector-id/, 'title'],
  [/type|class|built_in|params/, 'type'],
  [/attr|attribute|property|variable|template-variable/, 'attribute'],
];

const LANGUAGES: Record<string, string> = {
  rs: 'rust', ts: 'typescript', tsx: 'typescript', mts: 'typescript', js: 'javascript', jsx: 'javascript', mjs: 'javascript', cjs: 'javascript',
  py: 'python', rb: 'ruby', go: 'go', java: 'java', kt: 'kotlin', kts: 'kotlin', swift: 'swift', c: 'c', h: 'c', cc: 'cpp', cpp: 'cpp', hpp: 'cpp',
  cs: 'csharp', php: 'php', sh: 'bash', bash: 'bash', zsh: 'bash', shell: 'bash', yml: 'yaml', yaml: 'yaml', json: 'json', toml: 'ini', ini: 'ini',
  md: 'markdown', html: 'xml', xml: 'xml', svg: 'xml', vue: 'xml', css: 'css', scss: 'scss', less: 'less', sql: 'sql', lua: 'lua', diff: 'diff', graphql: 'graphql',
};

export function languageOf(nameOrPath: string): string | null {
  const name = nameOrPath.toLowerCase();
  const known = LANGUAGES[name.split('.').at(-1) ?? ''] ?? name;
  return lowlight.registered(known) ? known : null;
}

function kindOf(node: Node): keyof Syntax | null {
  const names = Array.isArray(node.properties?.className) ? node.properties.className.join(' ') : '';
  return KINDS.find(([pattern]) => pattern.test(names))?.[1] ?? null;
}

function walk(nodes: Node[], kind: Piece['kind'], lines: Piece[][]): void {
  for (const node of nodes) {
    if (node.type === 'text') {
      const [first = '', ...rest] = (node.value ?? '').split('\n');
      push(lines, first, kind);
      for (const text of rest) {
        lines.push([]);
        push(lines, text, kind);
      }
      continue;
    }
    walk(node.children ?? [], kindOf(node) ?? kind, lines);
  }
}

function push(lines: Piece[][], text: string, kind: Piece['kind']): void {
  if (text !== '') {
    lines.at(-1)?.push({ text, kind });
  }
}

export function highlight(code: string, language: string | null): Piece[][] {
  const known = language === null || code.length > MOST_CHARS ? null : languageOf(language);
  if (known === null) {
    return code.split('\n').map((text) => (text === '' ? [] : [{ text, kind: null }]));
  }
  const lines: Piece[][] = [[]];
  walk(lowlight.highlight(known, code).children as Node[], null, lines);
  return lines;
}
