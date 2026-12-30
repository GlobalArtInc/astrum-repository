import { describe, expect, it } from 'vitest';

const SOURCES = import.meta.glob<string>('/src/**/*.{ts,tsx}', {
  query: '?raw',
  import: 'default',
  eager: true,
});
const IMPORT = /^(?:import|export)\s+(type\s+)?(?:[\w$*{}\s,]+?\sfrom\s+)?'([^']+)'|\bimport\(\s*'([^']+)'/gm;
const COMPONENT = /\.tsx$/;
const ASSET = /\.(css|json)$/;
const SUFFIXES = ['', '.ts', '.tsx', '/index.ts', '/index.tsx'];
const TYPE_ONLY_BARRELS = ['/src/i18n/index.ts', '/src/ui/index.ts'];

const PURE = [
  '/src/areas/blobstores/model.ts',
  '/src/areas/browse/details/markdown.ts',
  '/src/areas/dashboard/growth.ts',
  '/src/areas/replication/model.ts',
  '/src/areas/repositories/model/access.ts',
];

function resolve(from: string, specifier: string): string {
  const { pathname } = new URL(specifier, `file://${from}`);
  const found = SUFFIXES.map((suffix) => `${pathname}${suffix}`).find((path) => path in SOURCES);
  if (!found) {
    throw new Error(`${from} imports "${specifier}", which is not a source file`);
  }
  return found;
}

function outsidersBehind(entry: string): string[] {
  const outsiders = new Set<string>();
  const seen = new Set<string>();
  const queue = [entry];
  for (const file of queue) {
    if (seen.has(file)) {
      continue;
    }
    seen.add(file);
    if (COMPONENT.test(file)) {
      outsiders.add(file);
    }
    const source = SOURCES[file];
    if (source === undefined) {
      throw new Error(`${file} is not a source file`);
    }
    for (const [, typeOnly, declared, dynamic] of source.matchAll(IMPORT)) {
      const specifier = declared ?? dynamic ?? '';
      if (!specifier.startsWith('.')) {
        outsiders.add(specifier);
      } else if (!ASSET.test(specifier)) {
        const target = resolve(file, specifier);
        if (!typeOnly || !TYPE_ONLY_BARRELS.includes(target)) {
          queue.push(target);
        }
      }
    }
  }
  return [...outsiders].sort();
}

describe('the modules shared with another UI', () => {
  it.each(PURE)('%s reaches no package and no component', (entry) => {
    expect(outsidersBehind(entry)).toEqual([]);
  });

  it('notices a package further down the chain', () => {
    expect(outsidersBehind('/src/areas/replication/api.ts')).toContain('react');
  });

  it('notices a component further down the chain', () => {
    expect(outsidersBehind('/src/ui/index.ts')).toContain('/src/ui/DateTime.tsx');
  });
});
