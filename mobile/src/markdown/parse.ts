import { Lexer, type Token, type Tokens } from 'marked';

export type { Token, Tokens };

const LINKED = /^(https?:|mailto:)/i;
const TASK = /\bT-\d{3,}\b/g;

export function blocksOf(source: string): Token[] {
  return new Lexer({ gfm: true, breaks: true }).lex(source).filter((token) => token.type !== 'space' && token.type !== 'def');
}

export function webAddress(href: string): string | null {
  return LINKED.test(href) ? href : null;
}

const NAMED: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', '#39': "'", apos: "'", nbsp: ' ' };

export function unescaped(text: string): string {
  return text.replace(/&(#39|\w+);/g, (whole, name: string) => NAMED[name] ?? whole);
}

export type Run = { text: string; task: number | null };

export function taskRuns(text: string): Run[] {
  const runs: Run[] = [];
  let from = 0;
  for (const match of text.matchAll(TASK)) {
    if (match.index > from) {
      runs.push({ text: text.slice(from, match.index), task: null });
    }
    runs.push({ text: match[0], task: Number(match[0].slice(2)) });
    from = match.index + match[0].length;
  }
  if (from < text.length) {
    runs.push({ text: text.slice(from), task: null });
  }
  return runs;
}
