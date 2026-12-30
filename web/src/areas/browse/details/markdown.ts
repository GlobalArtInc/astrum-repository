export interface TextNode {
  kind: 'text';
  text: string;
}

export interface CodeSpanNode {
  kind: 'codeSpan';
  text: string;
}

interface SafeHrefBrand {
  readonly safeHref: true;
}

export type SafeHref = string & SafeHrefBrand;

export interface LinkNode {
  kind: 'link';
  href: SafeHref;
  children: Inline[];
}

export interface FormattedNode {
  kind: 'span' | 'strong' | 'del' | 'em';
  children: Inline[];
}

export interface BreakNode {
  kind: 'break';
}

export type Inline = TextNode | CodeSpanNode | LinkNode | FormattedNode | BreakNode;

export interface HeadingBlock {
  kind: 'heading';
  level: number;
  children: Inline[];
}

export interface ParagraphBlock {
  kind: 'paragraph';
  children: Inline[];
}

export interface CodeBlock {
  kind: 'code';
  text: string;
  language: string;
}

export interface QuoteBlock {
  kind: 'quote';
  blocks: Block[];
}

export interface ListBlock {
  kind: 'list';
  ordered: boolean;
  start: number;
  items: Block[][];
}

export interface TableBlock {
  kind: 'table';
  head: Inline[][];
  rows: Inline[][][];
}

export interface RuleBlock {
  kind: 'rule';
}

export type Block =
  HeadingBlock | ParagraphBlock | CodeBlock | QuoteBlock | ListBlock | TableBlock | RuleBlock;

const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^\s`]*)/;
const HEADING = /^ {0,3}(#{1,6})(?:[ \t]+(.*?))?(?:[ \t]+#+)?[ \t]*$/;
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE = /^ {0,3}>[ ]?(.*)$/;
const ITEM = /^( *)([-*+]|\d{1,9}[.)])(?:[ \t]+(.*))?$/;
const TABLE_RULE = /^[ \t]*\|?[ \t]*:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/;
const INLINE = new RegExp(
  [
    '(?<code>`+)(?<codeText>[\\s\\S]*?[^`])\\k<code>(?!`)',
    '!\\[(?<alt>[^\\]]*)\\]\\((?<src>[^)\\s]+)(?:\\s+"[^"]*")?\\)',
    '\\[(?<label>[^\\]]+)\\]\\((?<href>[^)\\s]+)(?:\\s+"[^"]*")?\\)',
    '<(?<auto>(?:https?:\\/\\/|mailto:)[^\\s>]+)>',
    '(?<bare>https?:\\/\\/[^\\s<]*[^\\s<.,;:!?)\\]\'"])',
    '\\*\\*(?<strong>[^\\s*](?:[\\s\\S]*?[^\\s])?)\\*\\*',
    '(?<![\\w])__(?<strongLine>[^\\s_](?:[\\s\\S]*?[^\\s])?)__(?![\\w])',
    '~~(?<strike>[^\\s~](?:[\\s\\S]*?[^\\s])?)~~',
    '\\*(?<em>[^\\s*](?:[\\s\\S]*?[^\\s*])?)\\*',
    '(?<![\\w])_(?<emLine>[^\\s_](?:[\\s\\S]*?[^\\s_])?)_(?![\\w])',
    '\\\\(?<escaped>[\\\\`*_{}\\[\\]()#+\\-.!|>~])',
    '(?<hard>(?: {2,}|\\\\)\\n)',
    '(?<soft>\\n)',
  ].join('|'),
  'g',
);

function link(href: SafeHref, children: Inline[]): LinkNode {
  return { kind: 'link', href, children };
}

function plain(text: string): TextNode {
  return { kind: 'text', text };
}

function inline(text: string): Inline[] {
  const out: Inline[] = [];
  let last = 0;
  for (const match of text.matchAll(INLINE)) {
    const start = match.index ?? 0;
    if (start > last) {
      out.push(plain(text.slice(last, start)));
    }
    last = start + match[0].length;
    const group = match.groups ?? {};
    if (group.code !== undefined) {
      const code = group.codeText ?? '';
      out.push({ kind: 'codeSpan', text: code.trim() === '' ? code : code.trim() });
    } else if (group.src !== undefined) {
      const href = safeHref(group.src);
      const shown = group.alt ? group.alt : group.src;
      out.push(href ? link(href, [plain(shown)]) : plain(shown));
    } else if (group.href !== undefined) {
      const href = safeHref(group.href);
      const children = inline(group.label ?? '');
      out.push(href ? link(href, children) : { kind: 'span', children });
    } else if (group.auto !== undefined) {
      const href = safeHref(group.auto);
      const shown = plain(group.auto.replace(/^mailto:/i, ''));
      out.push(href ? link(href, [shown]) : shown);
    } else if (group.bare !== undefined) {
      const href = safeHref(group.bare);
      const shown = plain(group.bare);
      out.push(href ? link(href, [shown]) : shown);
    } else if (group.strong !== undefined || group.strongLine !== undefined) {
      out.push({ kind: 'strong', children: inline(group.strong ?? group.strongLine ?? '') });
    } else if (group.strike !== undefined) {
      out.push({ kind: 'del', children: inline(group.strike) });
    } else if (group.em !== undefined || group.emLine !== undefined) {
      out.push({ kind: 'em', children: inline(group.em ?? group.emLine ?? '') });
    } else if (group.escaped !== undefined) {
      out.push(plain(group.escaped));
    } else if (group.hard !== undefined) {
      out.push({ kind: 'break' });
    } else {
      out.push(plain(' '));
    }
  }
  if (last < text.length) {
    out.push(plain(text.slice(last)));
  }
  return out;
}

function leading(line: string): number {
  return line.length - line.trimStart().length;
}

function startsBlock(line: string): boolean {
  return FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || ITEM.test(line);
}

function cells(line: string): string[] {
  let row = line.trim();
  if (row.startsWith('|')) {
    row = row.slice(1);
  }
  if (row.endsWith('|') && !row.endsWith('\\|')) {
    row = row.slice(0, -1);
  }
  return row.split(/(?<!\\)\|/).map((cell) => cell.trim().replace(/\\\|/g, '|'));
}

function closes(line: string, marker: string): boolean {
  const trimmed = line.trim();
  return trimmed.length >= marker.length && trimmed === marker.charAt(0).repeat(trimmed.length);
}

function listAt(lines: string[], start: number): [Block, number] {
  const at = (index: number) => lines[index] ?? '';
  const first = ITEM.exec(at(start));
  const indent = first?.[1]?.length ?? 0;
  const marker = first?.[2] ?? '-';
  const ordered = /\d/.test(marker);
  const items: string[][] = [];
  let offset = 0;
  let i = start;
  while (i < lines.length) {
    const line = at(i);
    const item = ITEM.exec(line);
    const itemIndent = item?.[1]?.length ?? 0;
    const itemMarker = item?.[2] ?? '';
    if (item && itemIndent <= indent) {
      if (/\d/.test(itemMarker) !== ordered) {
        break;
      }
      items.push([item[3] ?? '']);
      offset = itemIndent + itemMarker.length + 1;
      i += 1;
      continue;
    }
    const current = items[items.length - 1] ?? [];
    if (line.trim() === '') {
      const next = lines[i + 1];
      if (next !== undefined && next.trim() !== '' && leading(next) > indent) {
        current.push('');
        i += 1;
        continue;
      }
      break;
    }
    if (leading(line) > indent) {
      current.push(line.slice(Math.min(leading(line), offset)));
      i += 1;
      continue;
    }
    if (current[current.length - 1] !== '' && !startsBlock(line)) {
      current.push(line.trim());
      i += 1;
      continue;
    }
    break;
  }
  return [
    {
      kind: 'list',
      ordered,
      start: ordered ? Number.parseInt(marker, 10) : 1,
      items: items.map((item) => blocks(item)),
    },
    i,
  ];
}

function blocks(lines: string[]): Block[] {
  const at = (index: number) => lines[index] ?? '';
  const out: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = at(i);
    if (line.trim() === '') {
      i += 1;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      const marker = fence[1] ?? '```';
      const body: string[] = [];
      const indent = leading(line);
      i += 1;
      while (i < lines.length && !closes(at(i), marker)) {
        body.push(at(i).slice(Math.min(leading(at(i)), indent)));
        i += 1;
      }
      i += 1;
      out.push({ kind: 'code', text: body.join('\n'), language: fence[2] ?? '' });
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      out.push({ kind: 'heading', level: heading[1]?.length ?? 1, children: inline(heading[2] ?? '') });
      i += 1;
      continue;
    }
    if (RULE.test(line)) {
      out.push({ kind: 'rule' });
      i += 1;
      continue;
    }
    if (QUOTE.test(line)) {
      const body: string[] = [];
      while (i < lines.length && at(i).trim() !== '') {
        body.push(QUOTE.exec(at(i))?.[1] ?? at(i));
        i += 1;
      }
      out.push({ kind: 'quote', blocks: blocks(body) });
      continue;
    }
    if (ITEM.test(line)) {
      const [list, next] = listAt(lines, i);
      out.push(list);
      i = next;
      continue;
    }
    const rule = lines[i + 1];
    if (line.includes('|') && rule?.includes('-') && TABLE_RULE.test(rule)) {
      const head = cells(line);
      const rows: string[][] = [];
      i += 2;
      while (i < lines.length && at(i).trim() !== '' && at(i).includes('|')) {
        rows.push(cells(at(i)));
        i += 1;
      }
      out.push({
        kind: 'table',
        head: head.map((cell) => inline(cell)),
        rows: rows.map((row) => head.map((_, column) => inline(row[column] ?? ''))),
      });
      continue;
    }
    const text = [line.trim()];
    i += 1;
    while (i < lines.length && at(i).trim() !== '' && !startsBlock(at(i))) {
      text.push(at(i).trim());
      i += 1;
    }
    out.push({ kind: 'paragraph', children: inline(text.join('\n')) });
  }
  return out;
}

export function parseMarkdown(source: string): Block[] {
  const lines = source
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.replace(/^\t+/, (tabs) => '    '.repeat(tabs.length)));
  return blocks(lines);
}

export function safeHref(url: string): SafeHref | null {
  return /^(https?:\/\/|mailto:)/i.test(url) ? (url as SafeHref) : null;
}
