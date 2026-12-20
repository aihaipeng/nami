/** Inventory quiescent lab data roots without opening file contents or following links.
 *
 * Pass all managed DB, media and cache roots for one app/lifecycle. st_blocks is
 * filesystem-reported allocation, not exclusive APFS physical space for clones.
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export interface DiskGroupStats {
  entries: number;
  logical_file_bytes: number;
  allocated_bytes: number;
}

export interface DiskReport {
  logical_file_bytes: number;
  allocated_bytes: number;
  groups: Record<string, DiskGroupStats>;
}

function classifyFile(name: string): string {
  if (name.endsWith('-wal')) return 'wal';
  if (name.endsWith('-shm')) return 'shm';
  if (name.endsWith('.db') || name.endsWith('.sqlite') || name.endsWith('.sqlite3')) {
    return 'database';
  }
  return 'other_files';
}

export function measure(
  rootsInput: readonly string[],
  options: { maxEntries?: number; maxDepth?: number } = {},
): DiskReport {
  const maxEntries = options.maxEntries ?? 2_000_000;
  const maxDepth = options.maxDepth ?? 64;
  const absRoots = rootsInput.map((root) => path.resolve(root));
  if (absRoots.length < 1 || absRoots.length > 32) {
    throw new Error('expected 1–32 existing, non-symlink data directories');
  }
  for (const root of absRoots) {
    let stat: fs.Stats;
    try {
      stat = fs.lstatSync(root);
    } catch {
      throw new Error('expected 1–32 existing, non-symlink data directories');
    }
    if (stat.isSymbolicLink() || !stat.isDirectory()) {
      throw new Error('expected 1–32 existing, non-symlink data directories');
    }
  }
  const roots = absRoots.map((root) => fs.realpathSync(root));
  for (let i = 0; i < roots.length; i++) {
    for (let j = i + 1; j < roots.length; j++) {
      const a = roots[i];
      const b = roots[j];
      const relAB = path.relative(a, b);
      const relBA = path.relative(b, a);
      const aContainsB = relAB === '' || (!relAB.startsWith('..') && !path.isAbsolute(relAB));
      const bContainsA = relBA === '' || (!relBA.startsWith('..') && !path.isAbsolute(relBA));
      if (aContainsB || bContainsA) {
        throw new Error('roots must be disjoint');
      }
    }
  }

  const groups: Record<string, DiskGroupStats> = {};
  const seenLinks = new Set<string>();
  let entries = 0;

  const visit = (target: string, depth: number, rootDevice: bigint): void => {
    entries += 1;
    if (entries > maxEntries || depth > maxDepth) {
      throw new Error('inventory budget exceeded; sample is incomplete');
    }
    const before = fs.lstatSync(target, { bigint: true });
    if (before.dev !== rootDevice) {
      throw new Error('unexpected mounted filesystem inside measured directory');
    }
    const directory = before.isDirectory();
    let category: string;
    if (directory) {
      category = 'directory_metadata';
    } else if (before.isSymbolicLink()) {
      category = 'symlinks';
    } else if (before.isFile()) {
      category = classifyFile(path.basename(target));
    } else {
      throw new Error('unsupported special file; sample is incomplete');
    }
    if (!directory && before.nlink > 1n) {
      const key = `${before.dev}:${before.ino}`;
      if (seenLinks.has(key)) return;
      seenLinks.add(key);
    }
    let bucket = groups[category];
    if (!bucket) {
      bucket = { entries: 0, logical_file_bytes: 0, allocated_bytes: 0 };
      groups[category] = bucket;
    }
    bucket.entries += 1;
    bucket.logical_file_bytes += directory ? 0 : Number(before.size);
    bucket.allocated_bytes += Number(before.blocks) * 512;
    if (directory) {
      const dir = fs.opendirSync(target);
      try {
        for (;;) {
          const child = dir.readSync();
          if (!child) break;
          visit(path.join(target, child.name), depth + 1, rootDevice);
        }
      } finally {
        dir.closeSync();
      }
      const after = fs.lstatSync(target, { bigint: true });
      if (before.ino !== after.ino || before.mtimeNs !== after.mtimeNs) {
        throw new Error('directory changed during measurement');
      }
    }
  };

  for (const root of roots) {
    visit(root, 0, fs.statSync(root, { bigint: true }).dev);
  }

  let logical = 0;
  let allocated = 0;
  for (const bucket of Object.values(groups)) {
    logical += bucket.logical_file_bytes;
    allocated += bucket.allocated_bytes;
  }
  return { logical_file_bytes: logical, allocated_bytes: allocated, groups };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  if (args.length === 0) {
    console.error('usage: node tools/benchmark-disk.ts <root> [root ...]');
    process.exit(2);
  }
  try {
    console.log(JSON.stringify(measure(args)));
  } catch (error) {
    console.error(`incomplete disk measurement: ${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  }
}
