import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { moment } from '../../src/format/clock';

describe('message times', () => {
  it('adds the day when it is not today, and the year when it is not this one', () => {
    const now = new Date(2026, 11, 27, 9, 0).getTime();
    assert.equal(moment(new Date(2026, 11, 27, 0, 5).getTime(), now), '00:05');
    assert.equal(moment(new Date(2026, 11, 26, 23, 59).getTime(), now), '26 Dec, 23:59');
    assert.equal(moment(new Date(2025, 11, 27, 9, 0).getTime(), now), '27 Dec 2025, 09:00');
  });
});
