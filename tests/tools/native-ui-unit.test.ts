import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  CASE_NAMES,
  checkReport,
  checkSelectedReport,
  checkSessionHost,
  type NativeUiReport,
  runNativeUi,
} from '../native/native-ui.ts';

function validReport(): NativeUiReport {
  return {
    runId: 'current',
    passed: true,
    cases: [{ name: 'geometry', passed: true }],
    domCases: [{ name: 'interaction', passed: true }],
    visiblePacedPresentation: {
      enabled: true,
      programmaticVisibleResizeObserved: true,
      postPresentationSamples: 120,
      observedLayerSamples: 240,
      maxModelPresentationDelta: 0,
      visibleLiveResizeVerified: false,
    },
  };
}

function withTempDir(fn: (dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-native-ui-unit-'));
  try {
    fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

describe('tests/native/native-ui.ts unit checks', () => {
  it.each([false, true])('smoke builds once and runs each case in a separate report (crossApp=%s)', (includeCrossApp) => {
    withTempDir((tmpDir) => {
      const calls: Array<unknown> = [];
      const env: NodeJS.ProcessEnv = {
        NAMI_UI_TEST_VISIBLE: '1',
        NAMI_UI_TEST_SMOKE: '1',
        NAMI_UI_TEST_CASE: 'clipboard-editor',
      };
      if (includeCrossApp) env.NAMI_UI_TEST_CROSS_APP = 'selection';
      runNativeUi({
        root: tmpDir,
        env,
        spawn: (command, args) => {
          calls.push([command, ...args]);
          return { status: 0 };
        },
        runNativeCase: (_target, report, visible, selected) => {
          calls.push([path.basename(report), visible, selected]);
        },
        log: () => {},
      });

      expect((calls[0] as string[]).slice(0, 4)).toEqual(['npm', 'run', 'tauri', '--']);
      const expected: Array<[string, boolean, string]> = [
        ['native-ui-smoke-clipboard-shortcuts-report.json', true, 'clipboard-shortcuts'],
        ['native-ui-smoke-clipboard-translate-shortcut-report.json', false, 'clipboard-translate-shortcut'],
        ['native-ui-smoke-clipboard-menu-paste-report.json', false, 'clipboard-menu-paste'],
        ['native-ui-smoke-selection-open-report.json', true, 'selection-open'],
        ['native-ui-smoke-translation-controls-report.json', false, 'translation-controls'],
        ['native-ui-smoke-translation-partial-report.json', false, 'translation-partial'],
        ['native-ui-smoke-record-display-shortcuts-report.json', true, 'record-display-shortcuts'],
        ['native-ui-smoke-clipboard-settings-report.json', false, 'clipboard-settings'],
        ['native-ui-smoke-clipboard-kind-text-report.json', false, 'clipboard-kind-text'],
        ['native-ui-smoke-clipboard-translate-report.json', false, 'clipboard-translate'],
        ['native-ui-smoke-clipboard-image-index-report.json', false, 'clipboard-image-index'],
        ['native-ui-smoke-unified-records-report.json', false, 'unified-records'],
      ];
      if (includeCrossApp) {
        expected.push(['native-ui-smoke-cross-app-report.json', true, 'cross-app']);
      }
      expect(calls.slice(1)).toEqual(expected);
    });
  });

  it('fresh denial is targeted and keeps its own report', () => {
    withTempDir((tmpDir) => {
      const calls: Array<[string, string | undefined]> = [];
      runNativeUi({
        root: tmpDir,
        env: { NAMI_UI_TEST_CASE: 'cross-app', NAMI_UI_TEST_CROSS_APP: 'denied-fresh' },
        spawn: () => {
          throw new Error('Normal bundle must not build');
        },
        runNativeCase: (_target, report, _visible, selected) => {
          calls.push([path.basename(report), selected]);
        },
        log: () => {},
      });
      expect(calls).toEqual([['native-ui-cross-app-denied-fresh-report.json', 'cross-app']]);
    });
  });

  it.each(['full', 'denied'])('session check %s does not rebuild the test bundle', (mode) => {
    withTempDir((tmpDir) => {
      const calls: Array<[string, boolean, string | undefined]> = [];
      runNativeUi({
        root: tmpDir,
        env: { NAMI_UI_TEST_CASE: 'cross-app', NAMI_UI_TEST_CROSS_APP: mode, NAMI_UI_TEST_VISIBLE: '1' },
        spawn: () => {
          throw new Error('Paired host must not rebuild');
        },
        runNativeCase: (_target, report, visible, selected) => {
          calls.push([path.basename(report), visible, selected]);
        },
        log: () => {},
      });
      expect(calls).toEqual([[`native-ui-cross-app-${mode}-report.json`, true, 'cross-app']]);
    });
  });

  it('revocation requires positive paste and matching host', () => {
    withTempDir((tmpDir) => {
      const host: Record<string, unknown> = {
        bundle: 'synthetic-path',
        consoleUid: 501,
        executableSha256: 'same',
        infoSha256: 'same',
      };
      const deps = {
        sessionHostIdentity: () => ({ ...host }),
        spawn: (command: string) => ({ status: command.endsWith('pgrep') ? 1 : 0 }),
      };
      const report = path.join(tmpDir, 'native-ui-cross-app-denied-report.json');
      const authorized = path.join(tmpDir, 'native-ui-cross-app-full-report.json');
      expect(() => checkSessionHost(path.join(tmpDir, 'nami'), report, 'denied', deps)).toThrow(/Run full successfully/);
      const verdict = {
        runId: 'authorized',
        testCase: 'cross-app',
        passed: true,
        cases: [],
        domCases: [{ name: CASE_NAMES['cross-app'], passed: true, samples: [{ axAuthorized: true }] }],
        permissionPair: { host: { ...host }, mode: 'full' },
      };
      fs.writeFileSync(authorized, JSON.stringify(verdict), 'utf8');
      expect(() => checkSessionHost(path.join(tmpDir, 'nami'), report, 'denied', deps)).toThrow();
      verdict.domCases[0].samples.push({ actualExternalPasteReceived: true } as never);
      fs.writeFileSync(authorized, JSON.stringify(verdict), 'utf8');
      expect(checkSessionHost(path.join(tmpDir, 'nami'), report, 'denied', deps).authorizedRunId).toBe('authorized');
      for (const key of Object.keys(host)) {
        const original = host[key];
        host[key] = 'changed';
        expect(() => checkSessionHost(path.join(tmpDir, 'nami'), report, 'denied', deps)).toThrow(
          /same prebuilt bundle and test login/,
        );
        host[key] = original;
      }
    });
  });

  it('session checks reject running production before launch', () => {
    withTempDir((tmpDir) => {
      expect(() =>
        checkSessionHost(path.join(tmpDir, 'nami'), path.join(tmpDir, 'report.json'), 'full', {
          spawn: () => ({ status: 0 }),
          sessionHostIdentity: () => {
            throw new Error('Must abort preflight');
          },
        }),
      ).toThrow(/Quit the production Nami/);
    });
  });

  it('session checks tolerate fallback uid 0', () => {
    withTempDir((tmpDir) => {
      const seen: Array<{ command: string; args: readonly string[] }> = [];
      const result = checkSessionHost(path.join(tmpDir, 'nami'), path.join(tmpDir, 'report.json'), 'full', {
        getUid: () => 0,
        spawn: (command, args) => {
          seen.push({ command, args });
          return { status: command.endsWith('pgrep') ? 1 : 0 };
        },
        sessionHostIdentity: () => ({ bundle: 'synthetic-path', consoleUid: 0 }),
      });
      expect(result.mode).toBe('full');
      expect([seen[0].command, seen[0].args[0], seen[0].args[1]]).toEqual(['/usr/bin/pgrep', '-u', '0']);
    });
  });

  it.each([
    'clipboard-shortcuts', 'clipboard-translate-shortcut', 'clipboard-menu-paste', 'record-display-shortcuts',
    'clipboard-kind-text', 'clipboard-translate', 'clipboard-details', 'clipboard-settings',
    'translation-settings', 'records-open', 'selection-open', 'records-pinned', 'memory-reclaim',
  ])('selected report accepts only its current complete case (%s)', (selected) => {
    const name = CASE_NAMES[selected];
    const result: NativeUiReport = {
      runId: 'current',
      testCase: selected,
      passed: true,
      cases: [],
      domCases: [{ name, passed: true, samples: [{}] }],
    };
    checkSelectedReport(result, 'current', selected);
    const mutations: Array<Partial<NativeUiReport>> = [
      { runId: 'old' },
      { testCase: 'clipboard-media' },
      { passed: false },
      { cases: [{ name: 'extra', passed: true }] },
      { domCases: [] },
      { domCases: [{ name: 'clipboard media layout', passed: true }] },
      { domCases: [{ name, passed: true, samples: [] }] },
      { domCases: [{ name, passed: false, samples: [{}] }] },
    ];
    for (const patch of mutations) {
      expect(() => checkSelectedReport({ ...result, ...patch }, 'current', selected)).toThrow();
    }
  });

  it('report accepts current success', () => {
    checkReport(validReport(), 'current', true);
  });

  it.each<[keyof NativeUiReport, unknown]>([
    ['runId', 'old'],
    ['passed', false],
    ['cases', []],
    ['domCases', []],
    ['domCases', [{ name: 'failed interaction', passed: false }]],
    ['visiblePacedPresentation', {}],
  ])('report rejects stale, failed, or incomplete result (%s)', (field, value) => {
    const result = validReport();
    (result as unknown as Record<string, unknown>)[field] = value;
    expect(() => checkReport(result, 'current', true)).toThrow();
  });

  it.each([
    ['enabled', false],
    ['programmaticVisibleResizeObserved', false],
    ['postPresentationSamples', 0],
    ['observedLayerSamples', 0],
    ['maxModelPresentationDelta', 2],
    ['visibleLiveResizeVerified', true],
  ] as const)('report rejects invalid presentation (%s)', (field, value) => {
    const result = validReport();
    (result.visiblePacedPresentation as Record<string, unknown>)[field] = value;
    expect(() => checkReport(result, 'current', true)).toThrow();
  });
});
