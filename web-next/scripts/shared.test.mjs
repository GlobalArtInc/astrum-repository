import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { copy, problems } from './shared.mjs';

function write(root, files) {
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, name)), { recursive: true });
    writeFileSync(join(root, name), text);
  }
}

function apps(names, web, next) {
  const root = mkdtempSync(join(tmpdir(), 'shared-'));
  write(join(root, 'web'), { 'public/theme.js': 'theme', ...web });
  write(join(root, 'next'), { 'shared.json': JSON.stringify(names), 'public/theme.js': 'theme', ...next });
  return { root, web: join(root, 'web'), next: join(root, 'next') };
}

test('copies the listed files and everything public', () => {
  const { root, web, next } = apps(
    ['api/client.ts'],
    { 'src/api/client.ts': 'client', 'src/api/query.ts': 'query', 'public/icon.svg': 'icon' },
    { 'src/api/client.ts': 'stale' },
  );
  try {
    copy(web, next);
    assert.equal(readFileSync(join(next, 'src/api/client.ts'), 'utf8'), 'client');
    assert.equal(readFileSync(join(next, 'public/icon.svg'), 'utf8'), 'icon');
    assert.deepEqual(problems(web, next), []);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('reports a changed, a missing and a removed file without touching them', () => {
  const { root, web, next } = apps(
    ['a.ts', 'b.ts', 'c.ts'],
    { 'src/a.ts': 'new', 'src/b.ts': 'b' },
    { 'src/a.ts': 'old', 'src/c.ts': 'c' },
  );
  try {
    assert.deepEqual(problems(web, next), [
      'differs from web: src/a.ts',
      'missing in web-next: src/b.ts',
      'gone from web: src/c.ts',
    ]);
    assert.equal(readFileSync(join(next, 'src/a.ts'), 'utf8'), 'old');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('reports extra public files and unlisted copies, but not the own files of web-next', () => {
  const { root, web, next } = apps(
    [],
    { 'src/api/client.ts': 'client', 'src/api/index.ts': 'all of web' },
    { 'src/api/client.ts': 'client', 'src/api/index.ts': 'a few', 'public/extra.js': 'extra' },
  );
  try {
    assert.deepEqual(problems(web, next), [
      'extra in web-next: public/extra.js',
      'copied but not in shared.json: src/api/client.ts',
    ]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('requires a sorted list without repeats', () => {
  for (const names of [
    ['b.ts', 'a.ts'],
    ['a.ts', 'b.ts', 'b.ts'],
  ]) {
    const files = { 'src/a.ts': 'a', 'src/b.ts': 'b' };
    const { root, web, next } = apps(names, files, files);
    try {
      assert.deepEqual(problems(web, next), ['shared.json is not sorted or repeats a path']);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  }
});
