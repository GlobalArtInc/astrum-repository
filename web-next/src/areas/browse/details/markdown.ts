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

interface Found {
  from: number;
  at: number;
}

type Seek = (pattern: RegExp, from: number) => number;

interface Scan {
  text: string;
  depth: number;
  seek: Seek;
  ticks: Map<number, number[]> | null;
  targets: Map<number, Target | null>;
}

interface Token {
  end: number;
  node: Inline | null;
}

interface Target {
  address: string;
  end: number;
}

interface Picture extends Target {
  alt: string;
}

interface Mark {
  kind: 'strong' | 'del' | 'em';
  sign: string;
  closer: RegExp;
}

interface Area {
  left: number;
}

export const BLOCK_DEPTH = 32;
export const INLINE_DEPTH = 16;
export const TABLE_AREA = 1_000_000;

const BLOCK_START = /^ *[-*+_#>`~\d]/;
const FENCE = /^ {0,3}(`{3,}|~{3,})\s*([^\s`]*)/;
const HEADING = /^ {0,3}(#{1,6})(?:[ \t](.*))?$/;
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE = /^ {0,3}>[ ]?(.*)$/;
const ITEM = /^( *)([-*+]|\d{1,9}[.)])(?:[ \t](.*))?$/;
const TABLE_RULE = /^[ \t]*(?:\|[ \t]*)?:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*(?:\|[ \t]*)?$/;
const LEADING_BLANKS = /^[ \t]+/;
const CLOSING_HASHES = /(?<![ \t])(?:[ \t]+#+)?[ \t]*$/;

const STRONG: Mark = { kind: 'strong', sign: '**', closer: /\*\*(?<=\S\*\*)/g };
const STRONG_LINE: Mark = { kind: 'strong', sign: '__', closer: /__(?<=\S__)(?!\w)/g };
const STRIKE: Mark = { kind: 'del', sign: '~~', closer: /~~(?<=\S~~)/g };
const EM: Mark = { kind: 'em', sign: '*', closer: /\*(?<=[^\s*]\*)/g };
const EM_LINE: Mark = { kind: 'em', sign: '_', closer: /_(?<=[^\s_]_)(?!\w)/g };

const NOT_PATH = /^(?:data:.*|https?:\/\/[^/?#]*)/i;
const AFTER_PATH = /[?#].*$/;
const OPEN_ESCAPE = /(?<!\\)(?:\\\\)*\\$/;
const HARD_BREAK = '  \n';

const WORD = /\w/;
const LETTER = /[\p{L}\p{N}]/u;
const SPACE = /\s/;
const NOT_BLANK = /[^ ]/g;
const NOT_SPACE = /\S/g;
const LABEL_END = /\]/g;
const TITLE_END = /"/g;
const ADDRESS_END = /[)\s]/g;
const AFTER_ANGLE = /[)\s]/;
const AUTO_END = /[>\s]/g;
const BARE_END = /[<\s]/g;
const AUTO_SCHEMES = ['https://', 'http://', 'mailto:'];
const BARE_SCHEMES = ['https://', 'http://'];
const BARE_TRAIL = '.,;:!?)]\'"';
const ESCAPABLE = '\\`*_{}[]()#+-.!|>~';

function link(href: SafeHref, children: Inline[]): LinkNode {
  return { kind: 'link', href, children };
}

function plain(text: string): TextNode {
  return { kind: 'text', text };
}

function addressed(address: string, shown: TextNode): Inline {
  const href = safeHref(address);
  return href ? link(href, [shown]) : shown;
}

function softened(text: string): string {
  return text.replaceAll(HARD_BREAK, '\n');
}

function seeker(text: string): Seek {
  const known = new Map<RegExp, Found>();
  return (pattern, from) => {
    const found = known.get(pattern);
    if (found && found.from <= from && from <= found.at) {
      return found.at;
    }
    pattern.lastIndex = from;
    const at = pattern.exec(text)?.index ?? text.length;
    known.set(pattern, { from, at });
    return at;
  };
}

function ticksIn(text: string): Map<number, number[]> {
  const ticks = new Map<number, number[]>();
  let start = text.indexOf('`');
  while (start !== -1) {
    const end = tickEnd(text, start);
    const starts = ticks.get(end - start) ?? [];
    starts.push(start);
    ticks.set(end - start, starts);
    start = text.indexOf('`', end);
  }
  for (const starts of ticks.values()) {
    starts.reverse();
  }
  return ticks;
}

function tickEnd(text: string, start: number): number {
  let end = start;
  while (text[end] === '`') {
    end += 1;
  }
  return end;
}

function codeAt(scan: Scan, start: number): Token {
  const { text } = scan;
  scan.ticks ??= ticksIn(text);
  const opened = tickEnd(text, start);
  for (let size = opened - start; size > 0; size -= 1) {
    const starts = scan.ticks.get(size) ?? [];
    while ((starts.at(-1) ?? opened) < opened) {
      starts.pop();
    }
    const close = starts.at(-1);
    if (close !== undefined) {
      const code = softened(text.slice(start + size, close));
      return { end: close + size, node: { kind: 'codeSpan', text: code.trim() || code } };
    }
  }
  return { end: opened, node: null };
}

function readTarget({ text, seek }: Scan, close: number): Target | null {
  if (!text.startsWith('](', close)) {
    return null;
  }
  const start = close + 2;
  const angle = text[start] === '<' ? seek(AUTO_END, start) : text.length;
  const angled = text[angle] === '>' && angle > start + 1 && AFTER_ANGLE.test(text.charAt(angle + 1));
  const end = angled ? angle + 1 : seek(ADDRESS_END, start);
  if (end === start) {
    return null;
  }
  const address = angled ? text.slice(start + 1, angle) : text.slice(start, end);
  if (text[end] === ')') {
    return { address, end: end + 1 };
  }
  const title = seek(NOT_SPACE, end);
  if (text[title] !== '"') {
    return null;
  }
  const titleEnd = seek(TITLE_END, title + 1);
  return text[titleEnd + 1] === ')' ? { address, end: titleEnd + 2 } : null;
}

function targetAt(scan: Scan, close: number): Target | null {
  const known = scan.targets.get(close);
  if (known !== undefined) {
    return known;
  }
  const target = readTarget(scan, close);
  scan.targets.set(close, target);
  return target;
}

function pictureAt(scan: Scan, start: number): Picture | null {
  if (!scan.text.startsWith('![', start)) {
    return null;
  }
  const close = scan.seek(LABEL_END, start + 2);
  const target = targetAt(scan, close);
  return target ? { ...target, alt: softened(scan.text.slice(start + 2, close)) } : null;
}

function imageAt(scan: Scan, start: number): Token | null {
  const picture = pictureAt(scan, start);
  if (!picture) {
    return null;
  }
  return { end: picture.end, node: addressed(picture.address, plain(picture.alt || picture.address)) };
}

function fileName(address: string): string {
  const path = address.replace(NOT_PATH, '').replace(AFTER_PATH, '');
  return path.slice(path.lastIndexOf('/') + 1);
}

function badgeAt(scan: Scan, start: number): Token | null {
  const picture = pictureAt(scan, start + 1);
  const target = picture ? targetAt(scan, scan.seek(NOT_SPACE, picture.end)) : null;
  if (!picture || !target) {
    return null;
  }
  const shown = picture.alt.trim() || fileName(picture.address) || target.address;
  return { end: target.end, node: addressed(target.address, plain(shown)) };
}

function linkAt(scan: Scan, start: number): Token | null {
  const close = scan.seek(LABEL_END, start + 1);
  const target = close > start + 1 ? targetAt(scan, close) : null;
  if (!target) {
    return null;
  }
  const href = safeHref(target.address);
  const children = inline(scan.text.slice(start + 1, close), scan.depth + 1);
  return { end: target.end, node: href ? link(href, children) : { kind: 'span', children } };
}

function autoAt({ text, seek }: Scan, start: number): Token | null {
  const scheme = AUTO_SCHEMES.find((prefix) => text.startsWith(prefix, start + 1));
  if (!scheme) {
    return null;
  }
  const end = seek(AUTO_END, start + 1);
  if (text[end] !== '>' || end === start + 1 + scheme.length) {
    return null;
  }
  const address = text.slice(start + 1, end);
  return { end: end + 1, node: addressed(address, plain(address.replace(/^mailto:/, ''))) };
}

function bareAt({ text, seek }: Scan, start: number): Token | null {
  const scheme = BARE_SCHEMES.find((prefix) => text.startsWith(prefix, start));
  if (!scheme) {
    return null;
  }
  let end = seek(BARE_END, start);
  while (BARE_TRAIL.includes(text.charAt(end - 1))) {
    end -= 1;
  }
  if (end <= start + scheme.length) {
    return null;
  }
  const address = text.slice(start, end);
  return { end, node: addressed(address, plain(address)) };
}

function coversNext(scan: Scan, start: number): boolean {
  switch (scan.text[start]) {
    case '\\':
      return escapeAt(scan, start) !== null;
    case '`':
      return codeAt(scan, start).node !== null;
    case '[':
      return targetAt(scan, scan.seek(LABEL_END, start + 1)) !== null;
    default:
      return false;
  }
}

function markAt(scan: Scan, start: number, { kind, sign, closer }: Mark): Token | null {
  const { text, seek } = scan;
  const first = start + sign.length;
  const opening = text.charAt(first);
  if (!text.startsWith(sign, start) || opening === '' || opening === sign[0] || SPACE.test(opening)) {
    return null;
  }
  if (sign[0] === '_' && WORD.test(text.charAt(start - 1))) {
    return null;
  }
  const near = seek(closer, first + 1);
  if (near === text.length) {
    return null;
  }
  const after = text.charAt(near + sign.length);
  const inside =
    near === first + 1 && (coversNext(scan, first) || (!LETTER.test(opening) && LETTER.test(after)));
  const far = inside ? seek(closer, first + 2) : near;
  const close = far < text.length ? far : near;
  const children = inline(text.slice(first, close), scan.depth + 1);
  return { end: close + sign.length, node: { kind, children } };
}

function escapeAt({ text }: Scan, start: number): Token | null {
  const next = text.charAt(start + 1);
  if (next === '\n') {
    return { end: start + 2, node: { kind: 'break' } };
  }
  return next !== '' && ESCAPABLE.includes(next) ? { end: start + 2, node: plain(next) } : null;
}

function blanksAt({ text, seek }: Scan, start: number): Token | null {
  if (text[start + 1] !== ' ') {
    return null;
  }
  const end = seek(NOT_BLANK, start);
  return text[end] === '\n' ? { end: end + 1, node: { kind: 'break' } } : { end, node: null };
}

function tokenAt(scan: Scan, start: number): Token | null {
  switch (scan.text[start]) {
    case '`':
      return codeAt(scan, start);
    case '!':
      return imageAt(scan, start);
    case '[':
      return badgeAt(scan, start) ?? linkAt(scan, start);
    case '<':
      return autoAt(scan, start);
    case 'h':
      return bareAt(scan, start);
    case '*':
      return markAt(scan, start, STRONG) ?? markAt(scan, start, EM);
    case '_':
      return markAt(scan, start, STRONG_LINE) ?? markAt(scan, start, EM_LINE);
    case '~':
      return markAt(scan, start, STRIKE);
    case '\\':
      return escapeAt(scan, start);
    case ' ':
      return blanksAt(scan, start);
    case '\n':
      return { end: start + 1, node: plain(' ') };
    default:
      return null;
  }
}

function inline(text: string, depth: number): Inline[] {
  if (depth === INLINE_DEPTH) {
    return [plain(text)];
  }
  const scan: Scan = { text, depth, seek: seeker(text), ticks: null, targets: new Map() };
  const out: Inline[] = [];
  let last = 0;
  let at = 0;
  while (at < text.length) {
    const token = tokenAt(scan, at);
    if (token?.node) {
      if (at > last) {
        out.push(plain(text.slice(last, at)));
      }
      out.push(token.node);
      last = token.end;
    }
    at = token ? token.end : at + 1;
  }
  if (last < text.length) {
    out.push(plain(text.slice(last)));
  }
  return out;
}

function headingText(raw: string): string {
  return raw.replace(LEADING_BLANKS, '').replace(CLOSING_HASHES, '');
}

function verbatim(lines: string[]): Block[] {
  const text = lines.join('\n').trim();
  return text === '' ? [] : [{ kind: 'paragraph', children: [plain(text)] }];
}

function trimmed(line: string): string {
  const text = line.trim();
  return line.endsWith('  ') && !OPEN_ESCAPE.test(text) ? `${text}  ` : text;
}

function leading(line: string): number {
  return line.length - line.trimStart().length;
}

function startsBlock(line: string): boolean {
  return (
    BLOCK_START.test(line) &&
    (FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || ITEM.test(line))
  );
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
  const marks = line.trim();
  return marks.length >= marker.length && marks === marker.charAt(0).repeat(marks.length);
}

function listAt(lines: string[], start: number, depth: number, area: Area): [Block, number] {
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
      items.push([(item[3] ?? '').replace(LEADING_BLANKS, '')]);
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
      current.push(trimmed(line));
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
      items: items.map((item) => blocks(item, depth + 1, area)),
    },
    i,
  ];
}

function blocks(lines: string[], depth: number, area: Area): Block[] {
  if (depth === BLOCK_DEPTH) {
    return verbatim(lines);
  }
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
      const children = inline(headingText(heading[2] ?? ''), 0);
      out.push({ kind: 'heading', level: heading[1]?.length ?? 1, children });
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
      out.push({ kind: 'quote', blocks: blocks(body, depth + 1, area) });
      continue;
    }
    if (ITEM.test(line)) {
      const [list, next] = listAt(lines, i, depth, area);
      out.push(list);
      i = next;
      continue;
    }
    const rule = lines[i + 1];
    if (line.includes('|') && rule?.includes('-') && TABLE_RULE.test(rule)) {
      const head = cells(line);
      const rows: Inline[][][] = [];
      const rest: string[] = [];
      i += 2;
      while (i < lines.length && at(i).trim() !== '' && at(i).includes('|')) {
        if (rest.length === 0 && area.left >= head.length) {
          const row = cells(at(i));
          rows.push(head.map((_, column) => inline(row[column] ?? '', 0)));
          area.left -= head.length;
        } else {
          rest.push(at(i));
        }
        i += 1;
      }
      out.push({
        kind: 'table',
        head: head.map((cell) => inline(cell, 0)),
        rows,
      });
      out.push(...verbatim(rest));
      continue;
    }
    const text = [trimmed(line)];
    i += 1;
    while (i < lines.length && at(i).trim() !== '' && !startsBlock(at(i))) {
      text.push(trimmed(at(i)));
      i += 1;
    }
    out.push({ kind: 'paragraph', children: inline(text.join('\n').trimEnd(), 0) });
  }
  return out;
}

export function parseMarkdown(source: string): Block[] {
  const lines = source
    .replace(/\r\n?/g, '\n')
    .split('\n')
    .map((line) => line.replace(/^\t+/, (tabs) => '    '.repeat(tabs.length)));
  return blocks(lines, 0, { left: TABLE_AREA });
}

export function safeHref(url: string): SafeHref | null {
  return /^(https?:\/\/|mailto:)/i.test(url) ? (url as SafeHref) : null;
}
