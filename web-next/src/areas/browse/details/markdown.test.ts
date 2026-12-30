import { describe, expect, it } from 'vitest';
import { parseMarkdown, safeHref } from './markdown';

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
});
