import { describe, expect, it } from 'vitest';
import {
  BLOCK_DEPTH,
  type Block,
  INLINE_DEPTH,
  type Inline,
  parseMarkdown,
  safeHref,
  TABLE_AREA,
} from './markdown';

const LONG = 200_000;
const GENEROUS = 10_000;

function inlineDepth(nodes: Inline[]): number {
  return Math.max(0, ...nodes.map((node) => ('children' in node ? 1 + inlineDepth(node.children) : 0)));
}

function blockDepth(blocks: Block[]): number {
  return Math.max(
    0,
    ...blocks.map((block) => {
      if (block.kind === 'quote') {
        return 1 + blockDepth(block.blocks);
      }
      return block.kind === 'list' ? 1 + Math.max(...block.items.map(blockDepth)) : 0;
    }),
  );
}

function outline(nodes: Inline[]): string {
  return nodes
    .map((node) => {
      switch (node.kind) {
        case 'text':
          return node.text;
        case 'codeSpan':
          return `code(${node.text})`;
        case 'link':
          return `link(${node.href}: ${outline(node.children)})`;
        case 'break':
          return ' break() ';
        default:
          return `${node.kind}(${outline(node.children)})`;
      }
    })
    .join('');
}

function paragraph(source: string): Inline[] {
  const [block] = parseMarkdown(source);
  return block?.kind === 'paragraph' ? block.children : [];
}

describe('the Markdown parser', () => {
  it('parses the usual blocks', () => {
    const source = [
      '# Install',
      '',
      'Run the **installer** with `sudo`.',
      '',
      '```bash',
      'curl -fLO https://example.org/install.sh',
      '```',
      '',
      '- one',
      '- two',
      '  - nested',
      '',
      '1. first',
      '2. second',
      '',
      '> a note',
      '',
      '| Name | Value |',
      '| --- | --- |',
      '| a | 1 |',
      '',
      '---',
    ].join('\n');
    expect(parseMarkdown(source).map((block) => block.kind)).toEqual([
      'heading',
      'paragraph',
      'code',
      'list',
      'list',
      'quote',
      'table',
      'rule',
    ]);
  });

  it('gives a link with a dangerous scheme no address in the tree', () => {
    expect(
      parseMarkdown('[click](javascript:void) ![pixel](data:image/png;base64,AAAA) <javascript:x>'),
    ).toEqual([
      {
        kind: 'paragraph',
        children: [
          { kind: 'span', children: [{ kind: 'text', text: 'click' }] },
          { kind: 'text', text: ' ' },
          { kind: 'text', text: 'pixel' },
          { kind: 'text', text: ' <javascript:x>' },
        ],
      },
    ]);
  });

  it('accepts only web and mail addresses', () => {
    expect(safeHref('https://example.org/guide')).toBe('https://example.org/guide');
    expect(safeHref('mailto:ops@example.org')).toBe('mailto:ops@example.org');
    expect(safeHref('/relative')).toBeNull();
    expect(safeHref('javascript:x')).toBeNull();
  });

  it.each([
    ['quotes', '>'],
    ['lists', '1. '],
  ])('keeps %s nested past the limit as text', (_, marker) => {
    const deep = parseMarkdown(`${marker.repeat(LONG)}end`);
    expect(blockDepth(deep)).toBe(BLOCK_DEPTH);
    expect(JSON.stringify(deep)).toContain(`${marker.repeat(LONG - BLOCK_DEPTH)}end`);
    expect(JSON.stringify(parseMarkdown(`${marker.repeat(BLOCK_DEPTH - 1)}**end**`))).toContain('strong');
  });

  it('keeps emphasis nested past the limit as text', () => {
    const nested = (levels: number) => paragraph(`${'__a '.repeat(levels)}end${'__'.repeat(levels)}`);
    expect(inlineDepth(nested(INLINE_DEPTH))).toBe(INLINE_DEPTH);
    expect(inlineDepth(nested(100))).toBe(INLINE_DEPTH);
    const rest = 100 - INLINE_DEPTH;
    expect(JSON.stringify(nested(100))).toContain(`"a ${'__a '.repeat(rest)}end${'__'.repeat(rest)}"`);
  });

  it('shows the rows of a huge table as text once its area is used up', () => {
    const width = 1_000;
    const fitting = TABLE_AREA / width;
    const lines = Array.from({ length: fitting + 2 }, (_, index) => `|row ${index}|`);
    const [table, rest, after] = parseMarkdown(['|a'.repeat(width), '|-|', ...lines, '', 'after'].join('\n'));
    const rows = table?.kind === 'table' ? table.rows : [];
    expect(rows).toHaveLength(fitting);
    expect(rows.at(-1)).toHaveLength(width);
    expect(rest).toEqual({
      kind: 'paragraph',
      children: [{ kind: 'text', text: `|row ${fitting}|\n|row ${fitting + 1}|` }],
    });
    expect(after?.kind).toBe('paragraph');
  });

  it.each([
    ['an asterisk', '*a b* c', 'em(a b) c'],
    ['an underscore', '_a b_ c', 'em(a b) c'],
    ['an underscore inside a word', 'snake_case_name', 'snake_case_name'],
    ['two asterisks', '**a b** c', 'strong(a b) c'],
    ['two underscores', '__a b__ c', 'strong(a b) c'],
    ['two tildes', '~~a b~~ c', 'del(a b) c'],
    ['one backtick', '`a *b*` c', 'code(a *b*) c'],
    ['two backticks', '`` a ` b `` c', 'code(a ` b) c'],
    ['three backticks', 'c ```a `` b```', 'c code(a `` b)'],
    ['a link with a title', '[a *b*](https://a.example "c d")', 'link(https://a.example: a em(b))'],
    ['an image', '![a](https://a.example/b.png)', 'link(https://a.example/b.png: a)'],
    ['an address in angle brackets', '<mailto:a@b.example>', 'link(mailto:a@b.example: a@b.example)'],
    ['a bare address', 'at https://a.example.', 'at link(https://a.example: https://a.example).'],
    ['an escaped mark', '\\*a\\*', '*a*'],
    ['a backslash before a line break', 'a\\\nb', 'a break() b'],
    ['one letter in asterisks', '*a* and *b*', 'em(a) and em(b)'],
    ['one letter in two asterisks', '**a** and **b**', 'strong(a) and strong(b)'],
    ['an escaped asterisk in two asterisks', '**\\***', 'strong(*)'],
    [
      'code that starts with the mark around it',
      '**`**kwargs`** *`*args`*',
      'strong(code(**kwargs)) em(code(*args))',
    ],
    [
      'a link that starts with the mark around it',
      '*[*](https://a.example)*',
      'em(link(https://a.example: *))',
    ],
    ['a bracket before an inner mark', '**(**kwargs)**', 'strong((**kwargs))'],
    ['one bracket in asterisks', '**(** a **)**', 'strong(() a strong())'],
    ['one backtick in asterisks', '**`** and **b**', 'strong(`) and strong(b)'],
    ['two spaces before a line break', '*a  \nb*  \nc  ', 'em(a break() b) break() c'],
    ['two spaces after an escaped backslash', 'a\\\\  \nb', 'a\\ break() b'],
    ['two spaces after a backslash', 'a\\  \nb', 'a break() b'],
    ['one space before a line break', 'a \nb', 'a b'],
    ['a line break inside code', '`a  \nb`', 'code(a\nb)'],
    ['a badge', '[![a](https://b.example/c.svg)](https://d.example)', 'link(https://d.example: a)'],
    ['two badges', '[![a](b.svg)](http://c) [![d](e.svg)](http://f)', 'link(http://c: a) link(http://f: d)'],
    ['a badge without a text', '[![](https://b.example/c.svg?d=/e)](http://f)', 'link(http://f: c.svg)'],
    ['a badge without a name', '[![](https://b.example)](http://f)', 'link(http://f: http://f)'],
    [
      'a badge with an embedded image',
      '[![](data:image/png;base64,a/b)](http://f)',
      'link(http://f: http://f)',
    ],
    [
      'a badge with an address in angle brackets',
      '[![a](b.svg)](<https://c.example/(d)>)',
      'link(https://c.example/(d): a)',
    ],
    ['an unsafe address in angle brackets', '[a](<javascript:b>)', 'span(a)'],
    ['a badge with an unsafe address', '[![a](https://b.example/c.svg)](javascript:d)', 'a'],
  ])('reads %s', (_, source, expected) => {
    expect(outline(paragraph(source))).toBe(expected);
  });

  it('breaks the lines of a list item after two spaces', () => {
    const [list] = parseMarkdown('- a  \n  b  \nc  \nd');
    const [item] = list?.kind === 'list' ? list.items : [];
    expect(item?.map((block) => (block.kind === 'paragraph' ? outline(block.children) : ''))).toEqual([
      'a break() b break() c break() d',
    ]);
  });

  it('keeps an escaped pipe inside its cell', () => {
    const [table] = parseMarkdown('a | b\n--|--\nc \\| d | `e`');
    const rows = table?.kind === 'table' ? table.rows : [];
    expect(rows.map((row) => row.map(outline))).toEqual([['c | d', 'code(e)']]);
  });

  it('strips only the closing marks of a heading', () => {
    expect(parseMarkdown('## C# and F#  ## \n# #\n#')).toEqual([
      { kind: 'heading', level: 2, children: [{ kind: 'text', text: 'C# and F#' }] },
      { kind: 'heading', level: 1, children: [{ kind: 'text', text: '#' }] },
      { kind: 'heading', level: 1, children: [] },
    ]);
  });

  it.each([
    ['spaces', `a${' '.repeat(LONG)}b`],
    ['spaces in a heading', `# a${' '.repeat(LONG)}b`],
    ['spaces in a table rule', `a|b\n-${' '.repeat(LONG)}:x`],
    ['open labels', '['.repeat(LONG)],
    ['open badges', '[![a'.repeat(LONG / 4)],
    ['open addresses', '[a](http://'.repeat(LONG / 10)],
    ['open emphasis', ' *a _b ~~c'.repeat(LONG / 10)],
    ['open code', '`` ` '.repeat(LONG / 5)],
  ])(
    'reads a long run of %s in time',
    (_, source) => {
      expect(parseMarkdown(source).length).toBeGreaterThan(0);
    },
    GENEROUS,
  );
});
