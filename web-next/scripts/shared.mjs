import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

const MANIFEST = 'shared.json';

function filesUnder(directory) {
  return readdirSync(directory, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => relative(directory, join(entry.parentPath, entry.name)).split(sep).join('/'))
    .sort();
}

function listed(next) {
  return JSON.parse(readFileSync(join(next, MANIFEST), 'utf8'));
}

function sharedPaths(web, next) {
  return [
    ...listed(next).map((name) => `src/${name}`),
    ...filesUnder(join(web, 'public')).map((name) => `public/${name}`),
  ];
}

function sameBytes(first, second) {
  return readFileSync(first).equals(readFileSync(second));
}

export function copy(web, next) {
  for (const path of sharedPaths(web, next)) {
    if (existsSync(join(web, path))) {
      mkdirSync(dirname(join(next, path)), { recursive: true });
      copyFileSync(join(web, path), join(next, path));
    }
  }
}

export function problems(web, next) {
  const found = [];
  const names = listed(next);
  if (names.join('\n') !== [...new Set(names)].sort().join('\n')) {
    found.push(`${MANIFEST} is not sorted or repeats a path`);
  }
  for (const path of sharedPaths(web, next)) {
    if (!existsSync(join(web, path))) {
      found.push(`gone from web: ${path}`);
    } else if (!existsSync(join(next, path))) {
      found.push(`missing in web-next: ${path}`);
    } else if (!sameBytes(join(web, path), join(next, path))) {
      found.push(`differs from web: ${path}`);
    }
  }
  for (const name of filesUnder(join(next, 'public'))) {
    if (!existsSync(join(web, 'public', name))) {
      found.push(`extra in web-next: public/${name}`);
    }
  }
  for (const name of filesUnder(join(next, 'src'))) {
    const original = join(web, 'src', name);
    if (!names.includes(name) && existsSync(original) && sameBytes(original, join(next, 'src', name))) {
      found.push(`copied but not in ${MANIFEST}: src/${name}`);
    }
  }
  return found;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const { values } = parseArgs({ options: { check: { type: 'boolean', default: false } } });
  const next = resolve(import.meta.dirname, '..');
  const web = resolve(next, '..', 'web');
  if (!values.check) {
    copy(web, next);
  }
  const found = problems(web, next);
  for (const line of found) {
    console.error(line);
  }
  process.exitCode = found.length > 0 ? 1 : 0;
}
