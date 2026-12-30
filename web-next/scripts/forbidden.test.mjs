import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { violations } from './forbidden.mjs';

function site(files) {
  const root = mkdtempSync(join(tmpdir(), 'forbidden-'));
  mkdirSync(join(root, 'src', 'shell'), { recursive: true });
  for (const [name, text] of Object.entries(files)) {
    writeFileSync(join(root, name), text);
  }
  return root;
}

test('reports every forbidden construct outside the branding file', () => {
  const root = site({
    'src/a.css': ':host ::ng-deep p {}',
    'src/b.html': '<p>ok</p>\n<div [innerHTML]="value"></div>',
    'src/c.ts': 'this.sanitizer.bypassSecurityTrustHtml(value);',
    'src/d.ts': "host: { '[innerHTML]': 'value' },",
  });
  try {
    assert.deepEqual(
      violations(root).map((line) => line.split(' is ')[0]),
      [
        'src/a.css:1: ::ng-deep',
        'src/b.html:2: [innerHTML]',
        'src/c.ts:1: bypassSecurityTrust',
        'src/d.ts:1: [innerHTML]',
      ],
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('reports writing HTML straight into the DOM', () => {
  const root = site({
    'src/a.ts': 'element.innerHTML = value;',
    'src/b.ts': 'element.outerHTML += value;',
    'src/c.ts': "element.insertAdjacentHTML('beforeend', value);",
    'src/d.ts': 'document.write(value);',
  });
  try {
    assert.deepEqual(
      violations(root).map((line) => line.split(' is ')[0]),
      [
        'src/a.ts:1: assigning HTML to the DOM',
        'src/b.ts:1: assigning HTML to the DOM',
        'src/c.ts:1: insertAdjacentHTML',
        'src/d.ts:1: document.write',
      ],
    );
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('allows the branding file and reading innerHTML from the DOM', () => {
  const root = site({
    'src/shell/branding.ts': 'template: `<div [innerHTML]="html()"></div>`; bypassSecurityTrustHtml(x);',
    'src/shell/sanitize.ts': 'return root.innerHTML;',
    'src/e.ts': 'return element.innerHTML === value;',
  });
  try {
    assert.deepEqual(violations(root), []);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
