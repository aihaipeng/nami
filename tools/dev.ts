/** Run isolated checks by UI, functional behavior, or a specific DFX concern. */
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

export const MODES = ['unit', 'native', 'native-visible', 'smoke', 'signing', 'tools'] as const;
export type Mode = (typeof MODES)[number];

export const SUITES = [
  'ui',
  'functional',
  'dfx-performance',
  'dfx-reliability',
  'dfx-security',
  'dfx-diagnostics',
  'dfx-compatibility',
  'all',
] as const;
export type Suite = (typeof SUITES)[number];

export const MACOS_SUITES: ReadonlySet<string> = new Set(['ui', 'dfx-security', 'all']);

export interface SuiteCommand {
  readonly command: readonly string[];
  readonly env: Readonly<Record<string, string>>;
}

export interface SpawnResult {
  readonly status: number | null;
  readonly stdout?: string | null;
}

export interface DevDeps {
  readonly root?: string;
  readonly platform?: NodeJS.Platform;
  readonly env?: NodeJS.ProcessEnv;
  readonly nodeExecutable?: string;
  readonly spawn?: (
    command: string,
    args: readonly string[],
    options: { cwd: string; env: NodeJS.ProcessEnv; captureStdout: boolean; shell: boolean },
  ) => SpawnResult;
  readonly writeOut?: (text: string) => void;
  readonly writeErr?: (text: string) => void;
}

function defaultSpawn(
  command: string,
  args: readonly string[],
  options: { cwd: string; env: NodeJS.ProcessEnv; captureStdout: boolean; shell: boolean },
): SpawnResult {
  const result = spawnSync(command, [...args], {
    cwd: options.cwd,
    env: options.env,
    shell: options.shell,
    encoding: 'utf8',
    stdio: options.captureStdout ? ['ignore', 'pipe', 'inherit'] : 'inherit',
  });
  if (result.error) throw result.error;
  return { status: result.status, stdout: result.stdout };
}

export function suiteCommands(
  suite: string,
  options: { platform?: NodeJS.Platform; nodeExecutable?: string } = {},
): SuiteCommand[] {
  const platform = options.platform ?? process.platform;
  const npm = platform === 'win32' ? 'npm.cmd' : 'npm';
  const node = options.nodeExecutable ?? process.execPath;
  const cargo = ['cargo', 'test', '--manifest-path', 'src-tauri/Cargo.toml'];

  const frontend = (project?: string): SuiteCommand => ({
    command: [npm, 'exec', '--', 'vitest', 'run', ...(project ? ['--project', project] : [])],
    env: {},
  });

  const vitest = (...files: string[]): SuiteCommand => ({
    command: [npm, 'exec', '--', 'vitest', 'run', ...files],
    env: {},
  });

  const rust = (filter?: string, ...opts: string[]): SuiteCommand => ({
    command: [...cargo, ...opts, ...(filter ? [filter] : [])],
    env: {},
  });

  const nodeScript = (script: string, env: Record<string, string> = {}): SuiteCommand => ({
    command: [node, script],
    env,
  });

  const hiddenNative: SuiteCommand[] = [
    nodeScript('tests/native/portable-ui.ts', { NAMI_UI_TEST_VISIBLE: '0' }),
    nodeScript('tests/native/native-ui.ts', { NAMI_UI_TEST_VISIBLE: '0' }),
  ];
  // The shared portable-host case already ran with the hidden native suite.
  const visibleNative = nodeScript('tests/native/native-ui.ts', { NAMI_UI_TEST_VISIBLE: '1' });
  const signing = nodeScript('tests/native/signing.ts');
  const tools: SuiteCommand[] = [
    nodeScript('tests/native/cross-app-fixture.ts'),
    nodeScript('tests/native/native-tools.ts'),
  ];
  const performance: SuiteCommand = {
    command: [
      ...cargo,
      '--release',
      '--lib',
      'database::clipboard::tests::benchmark_large_clipboard',
      '--',
      '--ignored',
      '--exact',
      '--nocapture',
    ],
    env: {},
  };
  const staticChecks: SuiteCommand[] = [
    { command: [npm, 'run', 'build'], env: {} },
    { command: ['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'], env: {} },
    {
      command: ['cargo', 'clippy', '--manifest-path', 'src-tauri/Cargo.toml', '--all-targets', '--', '-D', 'warnings'],
      env: {},
    },
    {
      command: [
        'cargo',
        'clippy',
        '--manifest-path',
        'src-tauri/Cargo.toml',
        '--all-targets',
        '--all-features',
        '--',
        '-D',
        'warnings',
      ],
      env: {},
    },
  ];

  const commands: Record<Suite, SuiteCommand[]> = {
    ui: [frontend('ui'), ...hiddenNative, visibleNative],
    functional: [
      frontend('functional'),
      rust('history::tests', '--lib'),
      rust('model::tests', '--lib'),
      rust('translation::tests', '--lib'),
    ],
    'dfx-performance': [performance],
    'dfx-reliability': [frontend('dfx-reliability'), rust('database::tests', '--lib')],
    'dfx-security': [
      frontend('dfx-security'),
      vitest('tests/tools/local-app.test.ts'),
      rust('selection::tests', '--bin', 'nami'),
      rust('platform::macos::', '--bin', 'nami'),
      signing,
    ],
    'dfx-diagnostics': [
      vitest(
        'tests/tools/repo-invariants.test.ts',
        'tests/tools/test-catalog.test.ts',
        'tests/tools/git-hooks.test.ts',
        'tests/tools/resource-benchmark.test.ts',
        'tests/tools/native-ui-unit.test.ts',
        'tests/tools/portable-ui-unit.test.ts',
        'tests/native/deep-scroll-probe.test.ts',
      ),
    ],
    'dfx-compatibility': [
      frontend('dfx-compatibility'),
      vitest('tests/tools/dev.test.ts', 'tests/tools/local-app.test.ts', 'tests/tools/portable-ui-unit.test.ts'),
      ...staticChecks,
    ],
    all: [
      ...staticChecks,
      frontend(),
      rust(),
      rust(undefined, '--all-features'),
      ...tools,
      ...hiddenNative,
      signing,
      performance,
      visibleNative,
    ],
  };

  if (!(suite in commands)) {
    throw new Error(`Unknown test suite: ${suite}`);
  }
  return commands[suite as Suite];
}

export class CliExit extends Error {
  readonly code: number | string;
  constructor(code: number | string) {
    super(String(code));
    this.code = code;
  }
}

export function runSuite(suite: string, deps: DevDeps = {}): number {
  const root = deps.root ?? ROOT;
  const platform = deps.platform ?? process.platform;
  const baseEnv = deps.env ?? process.env;
  const spawn = deps.spawn ?? defaultSpawn;
  const writeOut = deps.writeOut ?? ((text: string) => process.stdout.write(text));
  const writeErr = deps.writeErr ?? ((text: string) => process.stderr.write(text));

  if (MACOS_SUITES.has(suite) && platform !== 'darwin') {
    throw new CliExit(
      `${suite} checks require macOS for native or signing cases; `
        + 'use dfx-compatibility for shared checks. Skips do not verify platform behavior.',
    );
  }

  for (const { command, env: overrides } of suiteCommands(suite, { platform, nodeExecutable: deps.nodeExecutable })) {
    writeOut(`+ ${command.join(' ')}\n`);
    const environment: NodeJS.ProcessEnv = { ...baseEnv, NAMI_UI_TEST_VISIBLE: '0', ...overrides };
    const exact = command[0] === 'cargo' && command[1] === 'test' && command.includes('--exact');
    const shell = platform === 'win32' && command[0].endsWith('.cmd');
    const result = spawn(command[0], command.slice(1), {
      cwd: root,
      env: environment,
      captureStdout: exact,
      shell,
    });
    if (exact) {
      const stdout = result.stdout ?? '';
      writeOut(stdout);
      const separatorIdx = command.indexOf('--');
      const name = command[separatorIdx - 1];
      // With --nocapture a serial test's own output can interrupt its status line.
      const lines = stdout.split(/\r?\n/);
      if (
        (result.status ?? 1) === 0
        && !(
          lines.some((line) => line.startsWith(`test ${name} ... `))
          && lines.some((line) => line.startsWith('test result: ok. 1 passed;'))
        )
      ) {
        writeErr(`Exact test did not run and pass: ${name}\n`);
        return 1;
      }
    }
    if ((result.status ?? 1) !== 0) {
      return result.status ?? 1;
    }
  }
  return 0;
}

export function runMode(mode: Mode, deps: DevDeps = {}): number {
  const root = deps.root ?? ROOT;
  const platform = deps.platform ?? process.platform;
  const baseEnv = deps.env ?? process.env;
  const node = deps.nodeExecutable ?? process.execPath;
  const npm = platform === 'win32' ? 'npm.cmd' : 'npm';
  const spawn = deps.spawn ?? defaultSpawn;

  const execCommand = (command: readonly string[], env: NodeJS.ProcessEnv): number => {
    const shell = platform === 'win32' && command[0].endsWith('.cmd');
    const result = spawn(command[0], command.slice(1), {
      cwd: root,
      env,
      captureStdout: false,
      shell,
    });
    return result.status ?? 1;
  };

  if (mode === 'unit') {
    return execCommand([npm, 'exec', '--', 'vitest', 'run', '--project', 'tooling'], {
      ...baseEnv,
      NAMI_UI_TEST_VISIBLE: '0',
    });
  }

  const environment: NodeJS.ProcessEnv = {
    ...baseEnv,
    NAMI_UI_TEST_VISIBLE: mode === 'native-visible' || mode === 'smoke' ? '1' : '0',
  };

  if (mode === 'smoke') {
    delete environment.NAMI_UI_TEST_CASE;
    environment.NAMI_UI_TEST_SMOKE = '1';
    const commands: string[][] = [
      ...['translation_smoke_', 'ocr_search_', 'rich_text_smoke_'].map((name) => [
        'cargo',
        'test',
        '--manifest-path',
        'src-tauri/Cargo.toml',
        '--lib',
        name,
      ]),
      [npm, 'exec', '--', 'vitest', 'run', 'tests/frontend/translation-reliability.test.tsx'],
      [node, 'tests/native/cross-app-fixture.ts'],
      [node, 'tests/native/native-ui.ts'],
    ];
    for (const command of commands) {
      const code = execCommand(command, environment);
      if (code !== 0) return code;
    }
    return 0;
  }

  const modeCommands: Record<'native' | 'native-visible' | 'signing' | 'tools', string[][]> = {
    native: [
      [node, 'tests/native/portable-ui.ts'],
      [node, 'tests/native/native-ui.ts'],
    ],
    'native-visible': [
      [node, 'tests/native/portable-ui.ts'],
      [node, 'tests/native/native-ui.ts'],
    ],
    signing: [[node, 'tests/native/signing.ts']],
    tools: [
      [node, 'tests/native/cross-app-fixture.ts'],
      [node, 'tests/native/native-tools.ts'],
    ],
  };

  for (const command of modeCommands[mode]) {
    const code = execCommand(command, environment);
    if (code !== 0) return code;
  }
  return 0;
}

export function main(args: readonly string[] = process.argv.slice(2), deps: DevDeps = {}): void {
  const platform = deps.platform ?? process.platform;
  const choices: readonly string[] = [...MODES, ...SUITES];
  if (args.length !== 1 || !choices.includes(args[0])) {
    throw new CliExit(`Usage: node tools/dev.ts ${choices.join('|')}`);
  }
  const mode = args[0];
  if ((MODES as readonly string[]).includes(mode) && mode !== 'unit' && platform !== 'darwin') {
    throw new CliExit(
      `${mode} checks require macOS; use npm run verify:portable for shared checks. `
        + 'Windows/Linux native interaction is not verified by skipped macOS tests.',
    );
  }
  if ((SUITES as readonly string[]).includes(mode)) {
    throw new CliExit(runSuite(mode, deps));
  }
  throw new CliExit(runMode(mode as Mode, deps));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main();
  } catch (error) {
    if (error instanceof CliExit) {
      if (typeof error.code === 'string') {
        console.error(error.code);
        process.exit(1);
      }
      process.exit(error.code);
    }
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
