/** Unit tests for fast incremental Git hook planning and dirty-tree protection. */
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  planPreCommitCommands,
  planPrePushCommands,
  runPrePush,
  ZERO_SHA,
} from '../../tools/git-hooks.ts';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

describe('tools/git-hooks.ts', () => {
  it('pre-commit plans invariants and rustfmt only when Rust is staged', () => {
    expect(planPreCommitCommands(['src/App.tsx'], { windows: false })).toEqual([
      ['npm', 'exec', '--', 'vitest', 'run', 'tests/tools/repo-invariants.test.ts'],
    ]);
    expect(planPreCommitCommands(['src-tauri/src/windows.rs'], { windows: false })).toEqual([
      ['npm', 'exec', '--', 'vitest', 'run', 'tests/tools/repo-invariants.test.ts'],
      ['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'],
    ]);
  });

  it('pre-push plans incremental checks without local builds', () => {
    const docsOnly = planPrePushCommands(['AGENTS.md'], { root: ROOT, windows: false });
    expect(docsOnly).toEqual([['npm', 'exec', '--', 'vitest', 'run', '--project', 'tooling']]);

    const feCmds = planPrePushCommands(['src/settings/autoSave.ts', 'src/deleted-file.ts'], {
      root: ROOT,
      windows: false,
    });
    expect(feCmds).toEqual([
      ['npm', 'exec', '--', 'vitest', 'run', '--project', 'tooling'],
      ['npm', 'run', 'typecheck'],
      ['npm', 'exec', '--', 'vitest', 'related', '--run', '--passWithNoTests', 'src/settings/autoSave.ts'],
    ]);

    const rsCmds = planPrePushCommands(['src-tauri/src/windows.rs'], { root: ROOT, windows: false });
    expect(rsCmds).toEqual([
      ['npm', 'exec', '--', 'vitest', 'run', '--project', 'tooling'],
      ['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'],
      ['cargo', 'clippy', '--manifest-path', 'src-tauri/Cargo.toml', '--all-targets', '--', '-D', 'warnings'],
    ]);

    const flat = [...feCmds, ...rsCmds].map((cmd) => cmd.join(' ')).join(' ');
    expect(flat).not.toContain('vite build');
    expect(flat).not.toContain('tauri build');
    expect(flat).not.toContain('build:app');
    expect(flat).not.toContain('npm run build');
  });

  it('pre-push blocks dirty tracked files unless explicitly allowed', () => {
    let stderr = '';
    const blocked = runPrePush({}, '', {
      trackedDirtyFiles: () => ['tests/frontend/translation-service-ui.test.tsx'],
      writeErr: (text) => {
        stderr += text;
      },
    });
    expect(blocked).toBe(1);
    expect(stderr).toContain('translation-service-ui.test.tsx');

    const executed: Array<readonly (readonly string[])[]> = [];
    const allowed = runPrePush({ NAMI_ALLOW_DIRTY_PUSH: '1' }, '', {
      collectPushChangedFiles: () => ['AGENTS.md'],
      runCommands: (cmds) => {
        executed.push(cmds);
        return 0;
      },
    });
    expect(allowed).toBe(0);
    expect(executed).toHaveLength(1);
  });

  it('pre-push skips branch deletion ref', () => {
    let called = false;
    const stdinText = `refs/heads/old ${ZERO_SHA} refs/heads/old ${'a'.repeat(40)}\n`;
    const code = runPrePush({}, stdinText, {
      trackedDirtyFiles: () => [],
      runCommands: () => {
        called = true;
        return 0;
      },
    });
    expect(code).toBe(0);
    expect(called).toBe(false);
  });
});
