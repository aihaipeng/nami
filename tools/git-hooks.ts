/** Strict Git hooks that enforce repo invariants on commit and full local quality gates on push. */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const ZERO_SHA = '0'.repeat(40);
export const FRONTEND_CONFIGS: ReadonlySet<string> = new Set([
  'index.html',
  'package.json',
  'package-lock.json',
  'vite.config.ts',
  'tsconfig.json',
  'tsconfig.node.json',
]);

export type PushRef = readonly [string, string, string, string];

export interface GitHooksDeps {
  readonly windows?: boolean;
  readonly env?: NodeJS.ProcessEnv;
  readonly gitLines?: (args: readonly string[], env: NodeJS.ProcessEnv) => string[];
  readonly trackedDirtyFiles?: (env: NodeJS.ProcessEnv) => string[];
  readonly collectPushChangedFiles?: (refs: readonly PushRef[], env: NodeJS.ProcessEnv) => string[];
  readonly runCommands?: (commands: readonly (readonly string[])[], env: NodeJS.ProcessEnv) => number;
  readonly writeErr?: (text: string) => void;
}

export function hookEnv(
  baseEnv: NodeJS.ProcessEnv = process.env,
  options: { delimiter?: string; extraDirs?: readonly string[] } = {},
): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...baseEnv };
  // Cross-platform: Windows stores the path variable as `Path`, which becomes case-sensitive once spread.
  const pathKey = Object.keys(env).find((key) => key.toLowerCase() === 'path') ?? 'PATH';
  const delimiter = options.delimiter ?? path.delimiter;
  const extra = options.extraDirs ?? [
    path.join(os.homedir(), '.cargo', 'bin'),
    '/opt/homebrew/bin',
    '/usr/local/bin',
  ];
  const current = env[pathKey] ? env[pathKey].split(delimiter).filter(Boolean) : [];
  const normalizeEntry = (entry: string) => (delimiter === ';' ? entry.toLowerCase() : entry);
  const currentSet = new Set(current.map(normalizeEntry));
  const prefix = options.extraDirs
    ? extra.filter((dir) => !currentSet.has(normalizeEntry(dir)))
    : extra.filter(
        (dir) =>
          !currentSet.has(normalizeEntry(dir))
          && fs.existsSync(dir)
          && fs.statSync(dir).isDirectory(),
      );
  if (prefix.length > 0) {
    env[pathKey] = [...prefix, ...current].join(delimiter);
  }
  return env;
}

export function gitLines(args: readonly string[], env: NodeJS.ProcessEnv = process.env, root: string = ROOT): string[] {
  const result = spawnSync('git', [...args], {
    cwd: root,
    env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (result.error || result.status !== 0 || !result.stdout) {
    return [];
  }
  return result.stdout
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
}

export function parsePushRefs(stdinText: string): PushRef[] {
  const refs: PushRef[] = [];
  for (const raw of stdinText.split(/\r?\n/)) {
    const parts = raw.trim().split(/\s+/);
    if (parts.length === 4) {
      refs.push([parts[0], parts[1], parts[2], parts[3]]);
    }
  }
  return refs;
}

export function collectPushChangedFiles(
  refs: readonly PushRef[],
  env: NodeJS.ProcessEnv = process.env,
  linesFn: (args: readonly string[], env: NodeJS.ProcessEnv) => string[] = gitLines,
): string[] {
  const files: string[] = [];
  const seen = new Set<string>();
  const activeRefs = refs.filter(([, localSha]) => localSha !== ZERO_SHA);
  if (refs.length > 0 && activeRefs.length === 0) {
    return [];
  }

  const ranges: string[] = [];
  if (activeRefs.length > 0) {
    for (const [, localSha, , remoteSha] of activeRefs) {
      const hasRemote = remoteSha !== ZERO_SHA && linesFn(['rev-parse', '--verify', `${remoteSha}^{commit}`], env).length > 0;
      if (hasRemote) {
        ranges.push(`${remoteSha}..${localSha}`);
      } else {
        const base = linesFn(['merge-base', 'origin/main', localSha], env);
        ranges.push(base.length > 0 ? `${base[0]}..${localSha}` : `${localSha}~1..${localSha}`);
      }
    }
  } else {
    const upstream = linesFn(['rev-parse', '--abbrev-ref', '--symbolic-full-name', '@{u}'], env);
    if (upstream.length > 0) {
      ranges.push(`${upstream[0]}..HEAD`);
    } else {
      ranges.push('HEAD~1..HEAD');
    }
  }

  for (const revRange of ranges) {
    for (const filePath of linesFn(['diff', '--name-only', revRange], env)) {
      if (!seen.has(filePath)) {
        seen.add(filePath);
        files.push(filePath);
      }
    }
  }
  return files;
}

export function planPreCommitCommands(
  stagedFiles: readonly string[],
  options: { windows?: boolean } = {},
): string[][] {
  const windows = options.windows ?? process.platform === 'win32';
  const npm = windows ? 'npm.cmd' : 'npm';
  const commands: string[][] = [
    [npm, 'exec', '--', 'vitest', 'run', 'tests/tools/repo-invariants.test.ts'],
  ];
  if (stagedFiles.some((filePath) => filePath.startsWith('src-tauri/') && filePath.endsWith('.rs'))) {
    commands.push(['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check']);
  }
  return commands;
}

export function planPrePushCommands(
  changedFiles: readonly string[],
  options: { windows?: boolean } = {},
): string[][] {
  const windows = options.windows ?? process.platform === 'win32';
  const npm = windows ? 'npm.cmd' : 'npm';
  const commands: string[][] = [];

  const frontendChanged = changedFiles.some(
    (filePath) =>
      filePath.startsWith('src/')
      || filePath.startsWith('tests/frontend/')
      || filePath.startsWith('tools/')
      || filePath.startsWith('tests/tools/')
      || filePath.startsWith('tests/native/')
      || FRONTEND_CONFIGS.has(filePath),
  );
  if (frontendChanged) {
    // Full frontend build + all Vitest projects (includes the tooling/invariants project).
    commands.push([npm, 'run', 'build']);
    commands.push([npm, 'test']);
  } else {
    commands.push([npm, 'exec', '--', 'vitest', 'run', '--project', 'tooling']);
  }

  // `src-tauri/build.rs` compiles `src/themes/*.json` into Rust theme tables, so theme edits also gate Rust.
  const rustChanged = changedFiles.some(
    (filePath) =>
      filePath.startsWith('src-tauri/')
      || filePath.startsWith('src/themes/')
      || filePath === 'rust-toolchain.toml',
  );
  if (rustChanged) {
    commands.push(['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check']);
    commands.push([
      'cargo',
      'clippy',
      '--manifest-path',
      'src-tauri/Cargo.toml',
      '--all-targets',
      '--',
      '-D',
      'warnings',
    ]);
    commands.push([
      'cargo',
      'clippy',
      '--manifest-path',
      'src-tauri/Cargo.toml',
      '--all-targets',
      '--all-features',
      '--',
      '-D',
      'warnings',
    ]);
    commands.push(['cargo', 'test', '--manifest-path', 'src-tauri/Cargo.toml']);
    commands.push(['cargo', 'test', '--manifest-path', 'src-tauri/Cargo.toml', '--all-features']);
  }

  return commands;
}

export function trackedDirtyFiles(env: NodeJS.ProcessEnv = process.env, linesFn = gitLines): string[] {
  const unstaged = linesFn(['diff', '--name-only'], env);
  const staged = linesFn(['diff', '--cached', '--name-only'], env);
  return [...new Set([...unstaged, ...staged])].sort();
}

export function runCommands(commands: readonly (readonly string[])[], env: NodeJS.ProcessEnv = process.env): number {
  const windows = process.platform === 'win32';
  for (const command of commands) {
    console.log(`+ ${command.join(' ')}`);
    const result = spawnSync(command[0], command.slice(1), {
      cwd: ROOT,
      env,
      shell: windows && command[0].endsWith('.cmd'),
      stdio: 'inherit',
    });
    if (result.error) throw result.error;
    if ((result.status ?? 1) !== 0) {
      return result.status ?? 1;
    }
  }
  return 0;
}

export function runPreCommit(env: NodeJS.ProcessEnv, deps: GitHooksDeps = {}): number {
  const linesFn = deps.gitLines ?? gitLines;
  const runFn = deps.runCommands ?? runCommands;
  const staged = linesFn(['diff', '--cached', '--name-only', '--diff-filter=ACMR'], env);
  if (staged.length === 0) return 0;
  return runFn(planPreCommitCommands(staged, { windows: deps.windows }), env);
}

export function runPrePush(env: NodeJS.ProcessEnv, stdinText: string = '', deps: GitHooksDeps = {}): number {
  const dirtyFn = deps.trackedDirtyFiles ?? trackedDirtyFiles;
  const collectFn = deps.collectPushChangedFiles ?? collectPushChangedFiles;
  const runFn = deps.runCommands ?? runCommands;
  const writeErr = deps.writeErr ?? ((text: string) => process.stderr.write(text));

  if (env.NAMI_ALLOW_DIRTY_PUSH !== '1') {
    const dirty = dirtyFn(env);
    if (dirty.length > 0) {
      writeErr('pre-push blocked: uncommitted changes in tracked files can mask broken commits:\n');
      for (const filePath of dirty) {
        writeErr(`  - ${filePath}\n`);
      }
      writeErr('Commit or stash them first, or bypass with NAMI_ALLOW_DIRTY_PUSH=1 / git push --no-verify.\n');
      return 1;
    }
  }

  const refs = parsePushRefs(stdinText);
  if (refs.length > 0 && refs.every(([, localSha]) => localSha === ZERO_SHA)) {
    return 0;
  }

  const changed = collectFn(refs, env);
  return runFn(planPrePushCommands(changed, { windows: deps.windows }), env);
}

export function main(args: readonly string[] = process.argv.slice(2)): number {
  if (args.length !== 1 || (args[0] !== 'pre-commit' && args[0] !== 'pre-push')) {
    console.error('Usage: node tools/git-hooks.ts pre-commit|pre-push');
    return 1;
  }
  const env = hookEnv();
  if (args[0] === 'pre-commit') {
    return runPreCommit(env);
  }
  const stdinText = process.stdin.isTTY ? '' : fs.readFileSync(0, 'utf8');
  return runPrePush(env, stdinText);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exit(main());
}
