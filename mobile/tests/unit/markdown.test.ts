import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { blocksOf, spansOf } from '../../src/chat/markdown';

describe('message formatting', () => {
  it('splits headings, paragraphs, lists and code', () => {
    const blocks = blocksOf('# Plan\nFirst line\nsecond line\n\n- one\n  - two\n3. three\n```rust\nlet a = "**x**";\n\n# not a heading\n```\nafter');
    assert.deepEqual(
      blocks.map((block) => (block.kind === 'code' ? ['code', block.text] : [block.kind, block.spans.map((span) => span.text).join('')])),
      [
        ['heading', 'Plan'],
        ['text', 'First line\nsecond line'],
        ['item', 'one'],
        ['item', 'two'],
        ['item', 'three'],
        ['code', 'let a = "**x**";\n\n# not a heading'],
        ['text', 'after'],
      ],
    );
    assert.deepEqual(blocks.flatMap((block) => (block.kind === 'item' ? [[block.marker, block.depth]] : [])), [['•', 0], ['•', 1], ['3.', 0]]);
  });

  it('marks bold and code and shows where a link leads', () => {
    assert.deepEqual(spansOf('Run `a*b` **now**, see [docs](https://x.dev/a).'), [
      { text: 'Run ', style: 'plain' },
      { text: 'a*b', style: 'code' },
      { text: ' ', style: 'plain' },
      { text: 'now', style: 'bold' },
      { text: ', see ', style: 'plain' },
      { text: 'docs (https://x.dev/a)', style: 'plain' },
      { text: '.', style: 'plain' },
    ]);
  });

  it('loses no text it cannot format', () => {
    for (const text of ['**open', '`tick', '[a](', '| a | b |', '5 * 3 * 2', 'Проект 项目 🚀']) {
      assert.equal(spansOf(text).map((span) => span.text).join(''), text);
    }
    assert.deepEqual(blocksOf('```\nnever closed'), [{ kind: 'code', text: 'never closed' }]);
    assert.deepEqual(blocksOf(''), []);
  });
});
