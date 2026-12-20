import { describe, expect, it } from 'vitest';
import { checkPortableReport, EXPECTED_CASES, type PortableReport } from '../native/portable-ui.ts';

describe('tests/native/portable-ui.ts unit checks', () => {
  it.each(['old-run', 'failed', 'missing-case', 'missing-loading-case', 'duplicate-case', 'failed-case'])(
    'portable report rejects %s',
    (change) => {
      const result: PortableReport = {
        runId: 'current',
        passed: true,
        scope: 'real Tauri IPC',
        cases: [...EXPECTED_CASES].map((name) => ({ name, passed: true })),
      };
      if (change === 'old-run') result.runId = 'old';
      else if (change === 'failed') result.passed = false;
      else if (change === 'missing-loading-case') {
        result.cases = result.cases.filter((c) => c.name !== 'shared loading animation in clipboard view');
      } else if (change === 'duplicate-case') result.cases.push({ ...result.cases[0] });
      else if (change === 'failed-case') result.cases[0].passed = false;
      else result.cases.pop();
      expect(() => checkPortableReport(result, 'current')).toThrow();
    },
  );
});
