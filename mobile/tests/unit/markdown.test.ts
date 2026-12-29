import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { highlight, languageOf } from '../../src/markdown/highlight';
import { blocksOf, taskRuns, webAddress } from '../../src/markdown/parse';
import { plain } from '../../src/markdown/plain';

describe('markdown', () => {
  it('reads what agents write', () => {
    const types = blocksOf('# A\n\ntext\n\n- one\n- two\n\n```rust\nfn a() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n> said').map((token) => token.type);
    assert.deepEqual(types, ['heading', 'paragraph', 'list', 'code', 'table', 'blockquote']);
  });

  it('opens only web and mail addresses', () => {
    assert.equal(webAddress('https://x.dev'), 'https://x.dev');
    for (const href of ['javascript:alert(1)', 'file:///etc/passwd', 'intent://x', '/src/a.rs']) {
      assert.equal(webAddress(href), null);
    }
  });

  it('finds the tasks named in text', () => {
    assert.deepEqual(taskRuns('see T-004.').map(({ text, task }) => [text, task]), [['see ', null], ['T-004', 4], ['.', null]]);
    assert.deepEqual(taskRuns('GPT-5 and XT-0042').map((run) => run.task), [null]);
  });

  it('keeps every character and every line of highlighted code', () => {
    const code = 'fn a() {\n    // note\n\n    "x\\ny"\n}';
    const lines = highlight(code, 'rs');
    assert.equal(lines.map((pieces) => pieces.map((piece) => piece.text).join('')).join('\n'), code);
    assert.equal(lines[1].some((piece) => piece.kind === 'comment'), true);
    assert.equal(highlight('a\n\nb', 'no-such').length, 3);
  });

  it('knows a language by its file', () => {
    assert.deepEqual(['src/a.rs', 'b.tsx', 'c.unknown'].map(languageOf), ['rust', 'typescript', null]);
  });

  it('previews text on one line without its marks', () => {
    assert.equal(plain('## Done\n\n- **12** tests in `a.rs`, see [docs](https://x.dev)\n```sh\nls\n```'), 'Done 12 tests in a.rs, see docs ls');
    assert.equal(plain('snake_case stays'), 'snake_case stays');
  });
});
