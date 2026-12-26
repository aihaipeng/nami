/** Unit tests for strict Git hook planning and dirty-tree protection. */
import { describe, expect, it } from 'vitest';
import {
  hookEnv,
  planPreCommitCommands,
  planPrePushCommands,
  runPrePush,
  ZERO_SHA,
} from '../../tools/git-hooks.ts';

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

  it('pre-push plans full local quality gates per changed domain without release bundling', () => {
    const docsOnly = planPrePushCommands(['AGENTS.md'], { windows: false });
    expect(docsOnly).toEqual([['npm', 'exec', '--', 'vitest', 'run', '--project', 'tooling']]);

    const feCmds = planPrePushCommands(['src/settings/autoSave.ts'], { windows: false });
    expect(feCmds).toEqual([
      ['npm', 'run', 'build'],
      ['npm', 'test'],
    ]);

    const rsCmds = planPrePushCommands(['src-tauri/src/windows.rs'], { windows: false });
    expect(rsCmds).toEqual([
      ['npm', 'exec', '--', 'vitest', 'run', '--project', 'tooling'],
      ['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'],
      ['cargo', 'clippy', '--manifest-path', 'src-tauri/Cargo.toml', '--all-targets', '--', '-D', 'warnings'],
      ['cargo', 'clippy', '--manifest-path', 'src-tauri/Cargo.toml', '--all-targets', '--all-features', '--', '-D', 'warnings'],
      ['cargo', 'test', '--manifest-path', 'src-tauri/Cargo.toml'],
      ['cargo', 'test', '--manifest-path', 'src-tauri/Cargo.toml', '--all-features'],
    ]);

    // Theme JSON feeds both Vite and src-tauri/build.rs, so both frontend and Rust gates run.
    const themeCmds = planPrePushCommands(['src/themes/lunar.json'], { windows: false });
    expect(themeCmds[0]).toEqual(['npm', 'run', 'build']);
    expect(themeCmds[1]).toEqual(['npm', 'test']);
    expect(themeCmds).toContainEqual(['cargo', 'test', '--manifest-path', 'src-tauri/Cargo.toml', '--all-features']);

    const lockfileCmds = planPrePushCommands(['package-lock.json'], { windows: false });
    expect(lockfileCmds).toEqual([
      ['npm', 'run', 'build'],
      ['npm', 'test'],
    ]);

    const flat = [...feCmds, ...rsCmds, ...themeCmds].map((cmd) => cmd.join(' ')).join(' ');
    expect(flat).not.toContain('tauri build');
    expect(flat).not.toContain('build:app');
  });

  it('hookEnv preserves Windows Path key casing without duplicating PATH', () => {
    const updated = hookEnv(
      { Path: 'C:\\Windows\\System32;C:\\Program Files\\nodejs' },
      { delimiter: ';', extraDirs: ['C:\\Users\\dev\\.cargo\\bin', 'c:\\windows\\system32'] },
    );
    expect('PATH' in updated).toBe(false);
    expect(updated.Path).toBe('C:\\Users\\dev\\.cargo\\bin;C:\\Windows\\System32;C:\\Program Files\\nodejs');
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
