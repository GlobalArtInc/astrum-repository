import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve, sep } from 'node:path';
import { pathToFileURL } from 'node:url';

const ALLOWED = 'src/shell/branding.ts';
const SOURCES = /\.(ts|html|css)$/;
const RULES = [
  { name: '::ng-deep', pattern: /::ng-deep/ },
  {
    name: '[innerHTML]',
    pattern: /\[(inner|outer)html\]|bind-(inner|outer)html|(inner|outer)html=["']\{\{/i,
  },
  { name: 'bypassSecurityTrust', pattern: /bypassSecurityTrust/ },
  { name: 'assigning HTML to the DOM', pattern: /\.(inner|outer)HTML\s*(\+|\|\||&&|\?\?)?=(?!=)/ },
  { name: 'insertAdjacentHTML', pattern: /insertAdjacentHTML/ },
  { name: 'document.write', pattern: /\bdocument\.write(ln)?\b/ },
];

export function violations(root) {
  const found = [];
  for (const entry of readdirSync(join(root, 'src'), { recursive: true, withFileTypes: true })) {
    if (!entry.isFile() || !SOURCES.test(entry.name)) {
      continue;
    }
    const path = join(entry.parentPath, entry.name);
    const name = relative(root, path).split(sep).join('/');
    if (name === ALLOWED) {
      continue;
    }
    readFileSync(path, 'utf8')
      .split('\n')
      .forEach((line, index) => {
        for (const rule of RULES.filter((candidate) => candidate.pattern.test(line))) {
          found.push(`${name}:${index + 1}: ${rule.name} is only allowed in ${ALLOWED}`);
        }
      });
  }
  return found.sort();
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const found = violations(resolve(import.meta.dirname, '..'));
  for (const line of found) {
    console.error(line);
  }
  process.exitCode = found.length > 0 ? 1 : 0;
}
