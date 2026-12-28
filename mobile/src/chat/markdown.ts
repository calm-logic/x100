export type Span = { text: string; style: 'plain' | 'bold' | 'code' };
export type Block =
  | { kind: 'text'; spans: Span[] }
  | { kind: 'heading'; spans: Span[] }
  | { kind: 'item'; marker: string; depth: number; spans: Span[] }
  | { kind: 'code'; text: string };

const FENCE = /^\s*(`{3,}|~{3,})/;
const HEADING = /^#{1,6}\s+(.*)$/;
const ITEM = /^(\s*)([-*+]|\d{1,3}[.)])\s+(.*)$/;
const INLINE = /`([^`]+)`|\*\*([^*]+)\*\*|\[([^\]]+)\]\(([^()\s]+)\)/g;
const MAX_DEPTH = 3;

export function spansOf(text: string): Span[] {
  const spans: Span[] = [];
  let from = 0;
  const plain = (to: number) => {
    if (to > from) {
      spans.push({ text: text.slice(from, to), style: 'plain' });
    }
  };
  for (const match of text.matchAll(INLINE)) {
    const [whole, code, bold, label, address] = match;
    plain(match.index);
    if (code !== undefined) {
      spans.push({ text: code, style: 'code' });
    } else if (bold !== undefined) {
      spans.push({ text: bold, style: 'bold' });
    } else {
      spans.push({ text: label === address ? label : `${label} (${address})`, style: 'plain' });
    }
    from = match.index + whole.length;
  }
  plain(text.length);
  return spans;
}

export function blocksOf(source: string): Block[] {
  const blocks: Block[] = [];
  let paragraph: string[] = [];
  let code: { fence: string; lines: string[] } | null = null;
  const endParagraph = () => {
    if (paragraph.length > 0) {
      blocks.push({ kind: 'text', spans: spansOf(paragraph.join('\n')) });
      paragraph = [];
    }
  };
  for (const line of source.split('\n')) {
    const fence = FENCE.exec(line)?.[1];
    if (code !== null) {
      if (fence !== undefined && fence.startsWith(code.fence)) {
        blocks.push({ kind: 'code', text: code.lines.join('\n') });
        code = null;
      } else {
        code.lines.push(line);
      }
      continue;
    }
    const heading = HEADING.exec(line);
    const item = ITEM.exec(line);
    if (fence === undefined && heading === null && item === null && line.trim() !== '') {
      paragraph.push(line);
      continue;
    }
    endParagraph();
    if (fence !== undefined) {
      code = { fence, lines: [] };
    } else if (heading !== null) {
      blocks.push({ kind: 'heading', spans: spansOf(heading[1]) });
    } else if (item !== null) {
      const marker = /\d/.test(item[2]) ? item[2] : '•';
      const depth = Math.min(Math.floor(item[1].length / 2), MAX_DEPTH);
      blocks.push({ kind: 'item', marker, depth, spans: spansOf(item[3]) });
    }
  }
  endParagraph();
  if (code !== null) {
    blocks.push({ kind: 'code', text: code.lines.join('\n') });
  }
  return blocks;
}
