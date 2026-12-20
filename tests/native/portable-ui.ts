/** Isolated macOS portable-host UI regression runner and report validator. */
import { spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

export const EXPECTED_CASES: ReadonlySet<string> = new Set([
  'portable clipboard startup',
  'shared record presentation and menus',
  'shared loading animation in clipboard view',
  'single record scroll owner and pinned transparency',
  'adjacent notes use measured reversible height transitions',
  'portable clipboard layout preserves list across widths and details toggle',
]);

export interface PortableReport {
  runId: string;
  passed: boolean;
  error?: string;
  scope: string;
  cases: Array<{ name: string; passed: boolean }>;
}

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

export function checkPortableReport(result: PortableReport, runId: string): void {
  assert(result.runId === runId, 'Portable report belongs to an older run');
  assert(result.passed === true, result.error ?? 'Portable regression failed');
  assert(result.cases.length === EXPECTED_CASES.size, 'Portable cases are duplicated or missing');
  const names = new Set(result.cases.map((c) => c.name));
  assert(
    names.size === EXPECTED_CASES.size && [...EXPECTED_CASES].every((name) => names.has(name)),
    'Portable cases are duplicated or missing',
  );
  assert(result.cases.every((c) => c.passed === true), 'One or more portable cases failed');
  assert(result.scope.includes('real Tauri IPC'), 'Portable report scope missing real Tauri IPC');
}

export function runPortableUi(root: string = ROOT): void {
  if (process.platform !== 'darwin') {
    throw new Error('macOS graphical session required for this portable-host check');
  }
  const target = path.join(root, 'src-tauri/target/portable-ui-tests');
  fs.mkdirSync(target, { recursive: true });
  const reportPath = path.join(target, 'portable-ui-report.json');
  const build = spawnSync(
    'npm',
    [
      'run',
      'tauri',
      '--',
      'build',
      '--features',
      'ui-tests,portable-ui',
      '--config',
      path.join(root, 'tests/native/tauri.portable-tests.conf.json'),
    ],
    {
      cwd: root,
      env: { ...process.env, CARGO_TARGET_DIR: target },
      stdio: 'inherit',
    },
  );
  if (build.error) throw build.error;
  assert(build.status === 0, `Portable UI host build failed with ${build.status}`);
  const executable = path.join(target, 'release/bundle/macos/Nami Portable Tests.app/Contents/MacOS/nami');
  const runId = randomUUID().replaceAll('-', '');
  const run = spawnSync(executable, [], {
    cwd: root,
    timeout: 90_000,
    env: { ...process.env, NAMI_UI_TEST_REPORT: reportPath, NAMI_UI_TEST_RUN_ID: runId },
    stdio: 'inherit',
  });
  if (run.error) throw run.error;
  assert(fs.existsSync(reportPath), 'Portable host did not produce a report');
  const result = JSON.parse(fs.readFileSync(reportPath, 'utf8')) as PortableReport;
  checkPortableReport(result, runId);
  assert(run.status === 0, `Portable host exited with ${run.status}`);
  for (const item of result.cases) {
    console.log(`PASS ${item.name}`);
  }
  console.log(`Portable UI report: ${reportPath}\nScope: ${result.scope}`);
  console.log('Windows/Linux OS interactions, real mouse drags and material pixel quality remain unverified.');
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    runPortableUi();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
