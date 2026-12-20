/** Ensure named test projects neither omit nor duplicate tests. */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { SUITES } from '../../tools/dev.ts';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

function walkTestFiles(dir: string): string[] {
  if (!fs.existsSync(dir)) return [];
  const results: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) results.push(...walkTestFiles(full));
    else if (entry.name.endsWith('.test.ts') || entry.name.endsWith('.test.tsx')) results.push(full);
  }
  return results.sort();
}

function toPosixRelative(file: string, root: string = ROOT): string {
  return path.relative(root, file).split(path.sep).join('/');
}

describe('test catalog', () => {
  it('every test belongs to exactly one Vitest project', () => {
    const configuration = fs.readFileSync(path.join(ROOT, 'vite.config.ts'), 'utf8');
    const paths = [...configuration.matchAll(/'([^']+\.test\.tsx?)'/g)].map((m) => m[1]);
    const counts = new Map<string, number>();
    for (const p of paths) counts.set(p, (counts.get(p) ?? 0) + 1);
    const duplicates = [...counts.entries()].filter(([, count]) => count !== 1).map(([p]) => p);
    expect(duplicates, `Tests appear in multiple projects: ${JSON.stringify(duplicates)}`).toEqual([]);

    const actual = [
      ...walkTestFiles(path.join(ROOT, 'src')),
      ...walkTestFiles(path.join(ROOT, 'tests/frontend')),
      ...walkTestFiles(path.join(ROOT, 'tests/tools')),
      ...walkTestFiles(path.join(ROOT, 'tests/native')),
    ]
      .map((file) => toPosixRelative(file))
      .sort();

    expect([...new Set(paths)].sort()).toEqual(actual);
  });

  it('Windows-style paths normalize to portable relative components', () => {
    const normalized = path.win32
      .relative('C:\\repo', 'C:\\repo\\tests\\frontend\\clipboard-ui.test.tsx')
      .split('\\')
      .join('/');
    expect(normalized).toBe('tests/frontend/clipboard-ui.test.tsx');
  });

  it('public suite commands match the TypeScript runner', () => {
    const scripts = (
      JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')) as {
        scripts: Record<string, string>;
      }
    ).scripts;
    for (const suite of SUITES) {
      const name = `test:${suite.replaceAll('-', ':')}`;
      expect(scripts[name]).toBe(`node tools/dev.ts ${suite}`);
    }
  });
});
