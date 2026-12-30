import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { check, checkDictionaries, namespaceOf, usedKeys } from './i18n-check.mjs';

describe('the UI text check', () => {
  it('accepts matching dictionaries', () => {
    expect(
      checkDictionaries({
        demo: {
          en: {
            'demo.page.title': 'Title',
            'demo.page.files': { one: '{count} file', other: '{count} files' },
          },
          ru: {
            'demo.page.title': 'Заголовок',
            'demo.page.files': {
              one: '{count} файл',
              few: '{count} файла',
              many: '{count} файлов',
              other: '{count} файла',
            },
          },
        },
      }),
    ).toEqual([]);
  });

  it('finds missing keys, forms, placeholders and prefixes', () => {
    const problems = checkDictionaries({
      demo: {
        en: {
          'demo.page.title': 'Hello {name}',
          'demo.page.files': { one: '{count} file', other: '{count} files' },
          'other.page.x': 'X',
          'demo.short': 'Short',
          'demo.page.empty': ' ',
        },
        ru: {
          'demo.page.title': 'Привет',
          'demo.page.files': { one: '{count} файл', other: '{count} файла' },
          'demo.page.extra': 'Лишнее',
        },
      },
    });
    expect(problems).toEqual(
      expect.arrayContaining([
        'demo/en: "other.page.x" does not start with "demo."',
        'demo/en: "demo.short" is not <area>.<page>.<name>',
        'demo/en: "demo.page.empty" is empty',
        'demo/ru: "demo.page.title" has other placeholders than in en.json',
        'demo/ru: "demo.page.files" lacks the plural form "few"',
        'demo/ru: "demo.page.files" lacks the plural form "many"',
        'demo/ru: "demo.page.extra" is not in en.json',
        'demo/ru: "other.page.x" is missing',
      ]),
    );
  });

  it('finds keys used in the code', () => {
    const dynamic = ['$', '{name}'].join('');
    const text = `t('shell.menu.open'); const x = { label: "dashboard.menu.label" }; t(\`ui.table.${dynamic}\`); 'shell.only'`;
    expect(usedKeys(text, ['shell', 'dashboard', 'ui'])).toEqual(['shell.menu.open', 'dashboard.menu.label']);
  });

  it('names the owner of a dictionary', () => {
    expect(namespaceOf('/src/areas/browse/strings/en.json', '/src')).toBe('browse');
    expect(namespaceOf('/src/shell/strings/ru.json', '/src')).toBe('shell');
    expect(namespaceOf('/src/areas/browse/pages/strings/en.json', '/src')).toBeNull();
  });

  it('passes on the real dictionaries', () => {
    const { problems, count } = check(resolve('src'));
    expect(problems).toEqual([]);
    expect(count).toBeGreaterThan(100);
  });
});

describe('the UI text check of two applications', () => {
  let base;

  function write(path, text) {
    const file = join(base, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
  }

  beforeEach(() => {
    base = mkdtempSync(join(tmpdir(), 'i18n-check-'));
    write(
      'web/src/demo/strings/en.json',
      JSON.stringify({ 'demo.page.old': 'Old', 'demo.page.new': 'New', 'demo.page.none': 'None' }),
    );
    write('web/src/demo/page.ts', "t('demo.page.old');");
  });

  afterEach(() => rmSync(base, { recursive: true, force: true }));

  it('checks one application while the other has no folder', () => {
    const { problems, unused } = check(join(base, 'web/src'), join(base, 'web-next/src'));
    expect(problems).toEqual([]);
    expect(unused).toEqual(['demo.page.new', 'demo.page.none']);
  });

  it('counts the keys of both applications, templates included', () => {
    write('web-next/src/demo/page.html', `<h1>{{ t('demo.page.new') }}</h1><p title="demo.page.gone"></p>`);
    write('web-next/src/i18n/generated/en.ts', "export const en = { 'demo.page.none': 'None' };");
    const { problems, unused } = check(join(base, 'web/src'), join(base, 'web-next/src'));
    expect(problems).toEqual([expect.stringContaining('"demo.page.gone" is not in any dictionary')]);
    expect(unused).toEqual(['demo.page.none']);
  });

  it('leaves the tests of both applications out', () => {
    write('web/src/demo/page.test.ts', "t('demo.page.new'); t('demo.page.gone');");
    write('web-next/src/demo/page.spec.ts', "t('demo.page.new'); t('demo.page.gone');");
    write('web-next/src/demo/view.spec.tsx', "t('demo.page.none'); t('demo.page.gone');");
    const { problems, unused } = check(join(base, 'web/src'), join(base, 'web-next/src'));
    expect(problems).toEqual([]);
    expect(unused).toEqual(['demo.page.new', 'demo.page.none']);
  });
});
