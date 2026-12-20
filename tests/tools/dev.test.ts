import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import { CliExit, main, runSuite, SUITES, suiteCommands } from '../../tools/dev.ts';

function expectCliExit(fn: () => void): number | string {
  try {
    fn();
  } catch (error) {
    if (error instanceof CliExit) return error.code;
    throw error;
  }
  throw new Error('Expected CliExit');
}

function classifySmokePhase(command: string, args: readonly string[]): string {
  if (command === 'cargo') return args[args.length - 1];
  if (command === 'npm') return 'translation-ui';
  if (args[0] === 'tests/native/cross-app-fixture.ts') return 'cross-app-fixture';
  return 'native';
}

describe('tools/dev.ts', () => {
  it.each([
    ['native', '0'],
    ['native-visible', '1'],
  ] as const)('mode %s sets environment and preserves failure', (mode, visible) => {
    const calls: Array<{ command: string; args: readonly string[]; env: NodeJS.ProcessEnv }> = [];
    const code = expectCliExit(() =>
      main([mode], {
        platform: 'darwin',
        nodeExecutable: '/node',
        spawn: (command, args, opts) => {
          calls.push({ command, args, env: opts.env });
          return { status: 7 };
        },
      }),
    );
    expect(code).toBe(7);
    expect(calls[0].command).toBe('/node');
    expect(calls[0].args).toEqual(['tests/native/portable-ui.ts']);
    expect(calls[0].env.NAMI_UI_TEST_VISIBLE).toBe(visible);
  });

  it.each(['translation_smoke_', 'ocr_search_', 'rich_text_smoke_', 'translation-ui', 'cross-app-fixture', 'native'])(
    'smoke runs core cases and propagates failure at %s',
    (failedPhase) => {
      const calls: string[] = [];
      const code = expectCliExit(() =>
        main(['smoke'], {
          platform: 'darwin',
          nodeExecutable: '/node',
          env: { NAMI_UI_TEST_CASE: 'clipboard-editor' },
          spawn: (command, args, opts) => {
            const phase = classifySmokePhase(command, args);
            if (phase === 'translation-ui') {
              expect(args[args.length - 1]).toBe('tests/frontend/translation-reliability.test.tsx');
            }
            if (phase === 'native') {
              expect(args).toEqual(['tests/native/native-ui.ts']);
              expect(opts.env.NAMI_UI_TEST_CASE).toBeUndefined();
              expect(opts.env.NAMI_UI_TEST_SMOKE).toBe('1');
              expect(opts.env.NAMI_UI_TEST_VISIBLE).toBe('1');
            }
            calls.push(phase);
            return { status: phase === failedPhase ? 7 : 0 };
          },
        }),
      );
      expect(code).toBe(7);
      const phases = ['translation_smoke_', 'ocr_search_', 'rich_text_smoke_', 'translation-ui', 'cross-app-fixture', 'native'];
      expect(calls).toEqual(phases.slice(0, phases.indexOf(failedPhase) + 1));
    },
  );

  it.each(['win32', 'linux'] as const)('macOS checks refuse %s without running skipped tests', (platform) => {
    for (const mode of ['native', 'native-visible', 'smoke', 'signing', 'tools']) {
      const code = expectCliExit(() =>
        main([mode], {
          platform,
          spawn: () => {
            throw new Error('Must refuse before running skipped tests');
          },
        }),
      );
      expect(String(code)).toContain('require macOS');
    }
  });

  it('named suites have explicit commands and no implicit network tests', () => {
    expect(new Set(SUITES)).toEqual(
      new Set([
        'ui',
        'functional',
        'dfx-performance',
        'dfx-reliability',
        'dfx-security',
        'dfx-diagnostics',
        'dfx-compatibility',
        'all',
      ]),
    );
    for (const suite of SUITES) {
      const commands = suiteCommands(suite, { platform: 'darwin', nodeExecutable: '/node' });
      expect(commands.length).toBeGreaterThan(0);
      for (const { command } of commands) {
        expect(command.length).toBeGreaterThan(0);
        expect(command).not.toContain('live_services_translate_synthetic_text');
      }
      const ignored = commands.filter(({ command }) => command.includes('--ignored'));
      expect(ignored.length > 0).toBe(suite === 'all' || suite === 'dfx-performance');
      for (const { command } of ignored) {
        expect(command).toContain('database::clipboard::tests::benchmark_large_clipboard');
        expect(command).toContain('--exact');
      }
    }
  });

  it.each([
    ['ui', 'ui'],
    ['functional', 'functional'],
    ['dfx-reliability', 'dfx-reliability'],
    ['dfx-security', 'dfx-security'],
    ['dfx-compatibility', 'dfx-compatibility'],
  ])('frontend project mapping for %s -> %s', (suite, project) => {
    const [{ command }] = suiteCommands(suite, { platform: 'darwin', nodeExecutable: '/node' });
    expect(command.slice(1)).toEqual(['exec', '--', 'vitest', 'run', '--project', project]);
  });

  it('performance is release exact and does not launch native windows', () => {
    const commands = suiteCommands('dfx-performance', { platform: 'darwin', nodeExecutable: '/node' });
    expect(commands).toEqual([
      {
        command: [
          'cargo',
          'test',
          '--manifest-path',
          'src-tauri/Cargo.toml',
          '--release',
          '--lib',
          'database::clipboard::tests::benchmark_large_clipboard',
          '--',
          '--ignored',
          '--exact',
          '--nocapture',
        ],
        env: {},
      },
    ]);
  });

  it.each([
    ['running 0 tests\n\ntest result: ok. 0 passed; 0 failed', 0, 1],
    ['test other ... ok\ntest result: ok. 1 passed; 0 failed', 0, 1],
    ['test database::clipboard::tests::benchmark_large_clipboard ... ignored\ntest result: ok. 0 passed; 1 ignored', 0, 1],
    ['test database::clipboard::tests::benchmark_large_clipboard ... report\nok\ntest result: ok. 1 passed;', 0, 0],
    ['test database::clipboard::tests::benchmark_large_clipboard ... FAILED', 101, 101],
  ])('exact performance requires current named result (%#)', (output, code, expected) => {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-dev-test-'));
    try {
      let stdout = '';
      const result = runSuite('dfx-performance', {
        root: tmpDir,
        platform: 'darwin',
        spawn: () => ({ status: code, stdout: output }),
        writeOut: (text) => {
          stdout += text;
        },
        writeErr: () => {},
      });
      expect(result).toBe(expected);
      expect(stdout).toContain(output);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  it('security suite covers selection orchestration and macOS capture', () => {
    const rustChecks = suiteCommands('dfx-security', { platform: 'darwin', nodeExecutable: '/node' })
      .map((entry) => entry.command)
      .filter((cmd) => cmd[0] === 'cargo');
    expect(rustChecks.map((cmd) => cmd[cmd.length - 1])).toEqual(['selection::tests', 'platform::macos::']);
    expect(rustChecks.every((cmd) => cmd[cmd.length - 3] === '--bin' && cmd[cmd.length - 2] === 'nami')).toBe(true);
  });

  it('all runs native serially once and performance before visible', () => {
    const commands = suiteCommands('all', { platform: 'darwin', nodeExecutable: '/node' });
    const hidden = commands
      .map((entry, idx) => (entry.command.includes('tests/native/native-ui.ts') && entry.env.NAMI_UI_TEST_VISIBLE === '0' ? idx : -1))
      .filter((i) => i !== -1);
    const visible = commands
      .map((entry, idx) => (entry.env.NAMI_UI_TEST_VISIBLE === '1' ? idx : -1))
      .filter((i) => i !== -1);
    const performance = commands
      .map((entry, idx) => (entry.command.includes('--release') ? idx : -1))
      .filter((i) => i !== -1);
    expect(hidden).toHaveLength(1);
    expect(visible).toHaveLength(1);
    expect(performance).toHaveLength(1);
    expect(hidden[0]).toBeLessThan(performance[0]);
    expect(performance[0]).toBeLessThan(visible[0]);
    expect(commands[visible[0]].command[1]).toBe('tests/native/native-ui.ts');
  });

  it.each(['linux', 'win32'] as const)('native suites refuse %s before subprocess', (platform) => {
    for (const suite of ['ui', 'dfx-security', 'all']) {
      const code = expectCliExit(() =>
        runSuite(suite, {
          platform,
          spawn: () => {
            throw new Error('Must refuse before launch');
          },
        }),
      );
      expect(String(code)).toContain('require macOS');
    }
  });

  it.each(['functional', 'dfx-performance', 'dfx-reliability', 'dfx-diagnostics', 'dfx-compatibility'])(
    'shared suite %s runs on non-macOS',
    (suite) => {
      const calls: Array<{ env: NodeJS.ProcessEnv }> = [];
      const result = runSuite(suite, {
        platform: 'linux',
        nodeExecutable: '/node',
        spawn: (_cmd, _args, opts) => {
          calls.push({ env: opts.env });
          return {
            status: 0,
            stdout: 'test database::clipboard::tests::benchmark_large_clipboard ... ok\ntest result: ok. 1 passed; 0 failed',
          };
        },
        writeOut: () => {},
        writeErr: () => {},
      });
      expect(result).toBe(0);
      expect(calls).toHaveLength(suiteCommands(suite, { platform: 'linux', nodeExecutable: '/node' }).length);
      expect(calls.every((call) => call.env.NAMI_UI_TEST_VISIBLE === '0')).toBe(true);
    },
  );

  it('suite stops immediately on first failure', () => {
    let count = 0;
    const code = runSuite('all', {
      platform: 'darwin',
      nodeExecutable: '/node',
      spawn: () => {
        count += 1;
        return { status: count === 2 ? 23 : 0 };
      },
      writeOut: () => {},
      writeErr: () => {},
    });
    expect(code).toBe(23);
    expect(count).toBe(2);
  });

  it('unknown suite is rejected without running', () => {
    expect(() => suiteCommands('unknown')).toThrow(/Unknown test suite/);
    const code = expectCliExit(() => main(['unknown']));
    expect(String(code)).toContain('dfx-performance');
  });
});
