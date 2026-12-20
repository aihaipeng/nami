import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import { measure } from '../../tools/benchmark-disk.ts';

describe.skipIf(process.platform === 'win32')('tools/benchmark-disk.ts', () => {
  it('counts wal, shm, and shared hardlinks once without following symlinks', () => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-benchmark-disk-'));
    try {
      const root = path.join(tmpDir, 'app');
      fs.mkdirSync(root);
      const db = path.join(root, 'history.sqlite3');
      fs.writeFileSync(db, Buffer.alloc(128, 0x78));
      const wal = path.join(root, 'history.sqlite3-wal');
      fs.writeFileSync(wal, Buffer.alloc(64, 0x77));
      const shm = path.join(root, 'history.sqlite3-shm');
      fs.writeFileSync(shm, Buffer.alloc(32, 0x73));
      const media = path.join(root, 'a.png');
      fs.writeFileSync(media, Buffer.alloc(16, 0x70));
      fs.linkSync(media, path.join(root, 'b.png'));
      const outside = path.join(tmpDir, 'outside');
      fs.mkdirSync(outside);
      fs.writeFileSync(path.join(outside, 'private'), Buffer.alloc(8192, 0x7a));
      const link = path.join(root, 'link');
      fs.symlinkSync(outside, link, 'dir');

      const report = measure([root]);
      const groups = report.groups;
      expect(report.logical_file_bytes).toBe(240 + fs.lstatSync(link).size);
      expect(groups.wal.logical_file_bytes).toBe(64);
      expect(groups.shm.logical_file_bytes).toBe(32);
      expect(groups.other_files.entries).toBe(1);
      const unique = [root, db, wal, shm, media, link];
      const expectedAllocated = unique.reduce((sum, p) => sum + fs.lstatSync(p).blocks * 512, 0);
      expect(report.allocated_bytes).toBe(expectedAllocated);

      expect(() => measure([root], { maxEntries: 2 })).toThrow(/budget/);
      expect(() => measure([root, tmpDir])).toThrow(/disjoint/);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });
});
