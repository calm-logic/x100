import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { limitName } from '../../src/pairing/names';

describe('phone name', () => {
  it('keeps a short non-Latin name with emoji unchanged', () => {
    assert.equal(limitName('  Анна 📱  '), 'Анна 📱');
  });

  it('cuts at 100 UTF-16 units without splitting an emoji', () => {
    const cut = limitName('📱'.repeat(60));
    assert.equal(cut.length, 100);
    assert.equal(cut, '📱'.repeat(50));
  });

  it('cuts a name of Latin letters at 100 units', () => {
    assert.equal(limitName('x'.repeat(150)).length, 100);
  });

  it('returns an empty name for blank input', () => {
    assert.equal(limitName('   '), '');
  });
});
