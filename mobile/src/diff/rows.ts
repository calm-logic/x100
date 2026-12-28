import type { Changed, DiffLine, DiffPage, FileBody, FileDiff } from '../gateway/protocol';
import { counted } from '../format/values';
import { highlight, type Piece } from '../markdown/highlight';

const TAB = '    ';

export type FileRow = { type: 'file'; key: string; file: FileDiff; added: number; removed: number; folded: boolean };
export type HunkRow = { type: 'hunk'; key: string; text: string };
export type LineRow = { type: 'line'; key: string; path: string; line: DiffLine; pieces: Piece[] };
export type NoteRow = { type: 'note'; key: string; text: string };
export type DiffRow = FileRow | HunkRow | LineRow | NoteRow;

export type Drawn = { file: FileDiff; changed: Changed | undefined; rows: (HunkRow | LineRow | NoteRow)[] };

function noteOf(body: FileBody): string | null {
  switch (body) {
    case 'binary':
      return 'Binary file';
    case 'credentials':
      return 'A credential file. Its lines are never shown.';
    case 'nothing':
      return 'No lines changed';
    default:
      break;
  }
  if ('too_large' in body) {
    return `Too large to show: ${counted(body.too_large.lines, 'line')}`;
  }
  return 'generated' in body ? `Generated file: ${counted(body.generated.lines, 'line')}` : null;
}

function drawnRows({ path, body }: FileDiff): Drawn['rows'] {
  const note = noteOf(body);
  if (note !== null || typeof body === 'string' || !('hunks' in body)) {
    return [{ type: 'note', key: `${path}/note`, text: note ?? '' }];
  }
  return body.hunks.flatMap((hunk, index) => {
    const pieces = highlight(hunk.lines.map((line) => line.text.replaceAll('\t', TAB)).join('\n'), path);
    const lines = hunk.lines.map((line, at) => ({ type: 'line' as const, key: `${path}/${index}/${at}`, path, line, pieces: pieces[at] ?? [] }));
    const text = hunk.header.trim() === '' ? `Line ${hunk.new_start}` : hunk.header.trim();
    return [{ type: 'hunk' as const, key: `${path}/${index}`, text }, ...lines];
  });
}

export function drawnFiles(page: DiffPage): Drawn[] {
  const changed = new Map(page.changed.map((entry) => [entry.path, entry]));
  return page.files.map((file) => ({ file, changed: changed.get(file.path), rows: drawnRows(file) }));
}

export function rowsOf(files: Drawn[], folded: Set<string>): DiffRow[] {
  return files.flatMap(({ file, changed, rows }) => {
    const hidden = folded.has(file.path);
    const head: FileRow = { type: 'file', key: file.path, file, added: changed?.added ?? 0, removed: changed?.removed ?? 0, folded: hidden };
    return hidden ? [head] : [head, ...rows];
  });
}

export function longestLine(files: Drawn[]): number {
  return files.reduce((most, { rows }) => rows.reduce((held, row) => (row.type === 'line' ? Math.max(held, row.line.text.replaceAll('\t', TAB).length) : held), most), 0);
}
