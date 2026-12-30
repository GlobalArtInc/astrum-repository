import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const ROOT = resolve(import.meta.dirname, '..');
const PENDING = join(ROOT, 'pending');
const WEB = resolve(ROOT, '..', 'web');

export function readPending(directory) {
  return readdirSync(directory)
    .filter((name) => name.endsWith('.txt'))
    .sort()
    .flatMap((name) =>
      readFileSync(join(directory, name), 'utf8')
        .split('\n')
        .map((line) => line.trim())
        .filter((line) => line.length > 0)
        .map((title) => `${name.slice(0, -'.txt'.length)}.spec.ts ${title}`),
    );
}

function escapeRegExp(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function grepInvert(entries) {
  if (entries.length === 0) {
    return null;
  }
  return `(?:^|\\s)(?:${entries.map(escapeRegExp).join('|')})$`;
}

export function listedTitles(report) {
  const titles = [];
  const walk = (suite, path) => {
    for (const spec of suite.specs ?? []) {
      titles.push([...path, spec.title].join(' '));
    }
    for (const child of suite.suites ?? []) {
      walk(child, [...path, child.title]);
    }
  };
  for (const file of report.suites) {
    walk(file, [file.file]);
  }
  return titles;
}

export function staleEntries(entries, titles) {
  const known = new Set(titles);
  return entries.filter((entry, index) => !known.has(entry) || entries.indexOf(entry) !== index);
}

function playwright(args, options) {
  const result = spawnSync('corepack', ['pnpm', 'exec', 'playwright', 'test', ...args], {
    cwd: WEB,
    ...options,
  });
  if (result.error) {
    throw result.error;
  }
  return result;
}

function check(entries) {
  const listing = playwright(['--list', '--reporter=json'], {
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
  });
  if (listing.status !== 0) {
    console.error(listing.stdout, listing.stderr);
    return 1;
  }
  const titles = listedTitles(JSON.parse(listing.stdout));
  const stale = staleEntries(entries, titles);
  for (const entry of stale) {
    console.error(`no such test, or listed twice: ${entry}`);
  }
  const known = new Set(entries);
  console.log(`${titles.length} specs, ${titles.filter((title) => !known.has(title)).length} of them run`);
  return stale.length > 0 ? 1 : 0;
}

function run(entries, args) {
  const pattern = grepInvert(entries);
  const skipped = pattern === null ? [] : ['--grep-invert', pattern];
  return playwright([...skipped, '--pass-with-no-tests', ...args], { stdio: 'inherit' }).status ?? 1;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const [command, ...args] = process.argv.slice(2);
  if (command === 'check') {
    process.exitCode = check(readPending(PENDING));
  } else if (command === 'run') {
    process.exitCode = run(readPending(PENDING), args);
  } else {
    console.error('usage: pending.mjs check | run [playwright arguments]');
    process.exitCode = 2;
  }
}
