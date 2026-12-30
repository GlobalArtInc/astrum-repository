import { describe, expect, it } from 'vitest';
import {
  ADDRESS_LIMIT,
  BLOCK_DEPTH,
  type Block,
  INLINE_DEPTH,
  type Inline,
  PADDING_LIMIT,
  parseMarkdown,
  SPAN_LIMIT,
  safeHref,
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

  it('keeps markup longer than the limits as text', () => {
    const words = (length: number) => 'a'.repeat(length);
    const address = (length: number) => `https://${words(length - 'https://'.length)}`;
    expect(paragraph(`**${words(SPAN_LIMIT)}**`)[0]?.kind).toBe('strong');
    expect(paragraph(`**${words(SPAN_LIMIT + 1)}**`)).toEqual([
      { kind: 'text', text: `**${words(SPAN_LIMIT + 1)}**` },
    ]);
    expect(paragraph(address(ADDRESS_LIMIT))[0]?.kind).toBe('link');
    expect(paragraph(address(ADDRESS_LIMIT + 1))).toEqual([
      { kind: 'text', text: address(ADDRESS_LIMIT + 1) },
    ]);
  });

  it('stops filling the missing cells of a huge table', () => {
    const width = 1_000;
    const source = ['|a'.repeat(width), '|-|', ...Array.from({ length: width }, () => '|b|')].join('\n');
    const [table] = parseMarkdown(source);
    const rows = table?.kind === 'table' ? table.rows : [];
    expect(rows).toHaveLength(width);
    expect(rows[0]).toHaveLength(width);
    expect(rows.at(-1)).toEqual([[{ kind: 'text', text: 'b' }]]);
    expect(rows.flat().length).toBe(PADDING_LIMIT + width);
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
