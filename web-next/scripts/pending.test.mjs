import assert from 'node:assert/strict';
import { test } from 'node:test';
import { grepInvert, listedTitles, staleEntries } from './pending.mjs';

test('the pattern skips exactly the listed specs', () => {
  const pattern = new RegExp(grepInvert(['screenshots.spec.ts screens at 1440 (dark)']), 'i');
  assert.ok(pattern.test(' chromium screenshots.spec.ts screens at 1440 (dark)'));
  assert.ok(pattern.test('screenshots.spec.ts screens at 1440 (dark)'));
  assert.ok(!pattern.test('browse-screenshots.spec.ts screens at 1440 (dark)'));
  assert.ok(!pattern.test('screenshots.spec.ts screens at 1440 (dark) again'));
});

test('an empty list skips nothing', () => {
  assert.equal(grepInvert([]), null);
});

test('titles keep their describe blocks and stale or doubled entries are reported', () => {
  const titles = listedTitles({
    suites: [
      {
        file: 'a.spec.ts',
        specs: [{ title: 'one' }],
        suites: [{ title: 'screens', specs: [{ title: 'two' }] }],
      },
    ],
  });
  assert.deepEqual(titles, ['a.spec.ts one', 'a.spec.ts screens two']);
  assert.deepEqual(staleEntries(['a.spec.ts one', 'a.spec.ts gone', 'a.spec.ts one'], titles), [
    'a.spec.ts gone',
    'a.spec.ts one',
  ]);
});
