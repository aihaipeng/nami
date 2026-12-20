/** Isolated macOS native UI regression runner and report validators. */
import { spawnSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildCrossAppFixture } from './cross-app-fixture.ts';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

export const CASE_NAMES: Record<string, string> = {
  'clipboard-actions': 'clipboard action timing',
  'clipboard-editor': 'clipboard editor layout',
  'clipboard-media': 'clipboard media layout',
  'clipboard-kind-text': 'clipboard kind filters and text actions',
  'clipboard-translate': 'clipboard detail translate view',
  'unified-records': 'unified records panel',
  'records-geometry': 'records geometry',
  'records-open': 'records open and reopen readiness',
  'selection-open': 'selection empty summon and clipboard protection',
  'record-display-shortcuts': 'record previews and macOS window shortcuts',
  'clipboard-quick-paste': 'scoped numbered clipboard paste',
  'clipboard-menu-paste': 'clipboard menu formats and file reveal',
  'clipboard-translate-shortcut': 'clipboard Command-T focus routing',
  'clipboard-shortcuts': 'clipboard shortcut smoke through macOS and WebView',
  'records-pinned': 'shared pinned boundary coverage',
  'records-pointer': 'record pointer and keyboard action strip',
  'translation-controls': 'real WK standalone master-detail: pure React header, 3-row list, swap, narrow menu and auto-translate validation',
  'apple-translate': 'Apple Translate through WKWebView IPC and the native framework',
  'translation-partial': 'translation partial columns and retry through WKWebView IPC',
  'clipboard-settings': 'clipboard settings: recording, shortcuts, storage and protected cleanup through real WebView IPC',
  'translation-settings': 'translation settings: proxy validation and shortcut capture in WKWebView',
  'clipboard-capture-burst': 'clipboard burst sampling and idle cost',
  'clipboard-image-index': 'clipboard local image indexing and performance',
  'clipboard-details': 'clipboard full details and hover navigation',
  'cross-app': 'cross-process selection and clipboard safety',
  'clipboard-deep-scroll': 'ordinary row deep scroll and return',
  'memory-reclaim': 'idle 20s memory reclaim, 10x settings lifecycle, and interactive performance',
};

export const SMOKE_CASES: ReadonlyArray<readonly [string, boolean]> = [
  ['clipboard-shortcuts', true],
  ['clipboard-translate-shortcut', false],
  ['clipboard-menu-paste', false],
  ['selection-open', true],
  // This case measures standalone master-detail layout and DOM controls, not visible presentation frames.
  ['translation-controls', false],
  ['translation-partial', false],
  ['record-display-shortcuts', true],
  ['clipboard-settings', false],
  ['clipboard-kind-text', false],
  ['clipboard-translate', false],
  ['clipboard-image-index', false],
  ['unified-records', false],
];

export interface ReportCase {
  readonly name: string;
  readonly passed: boolean;
  readonly error?: string;
  readonly samples?: readonly Record<string, unknown>[];
}

export interface NativeUiReport {
  runId: string;
  testCase?: string;
  passed: boolean;
  scope?: string;
  cases: ReportCase[];
  domCases: ReportCase[];
  visiblePacedPresentation?: {
    enabled: boolean;
    programmaticVisibleResizeObserved: boolean;
    postPresentationSamples: number;
    observedLayerSamples: number;
    maxModelPresentationDelta: number;
    visibleLiveResizeVerified: boolean;
  };
  permissionPair?: {
    host: Record<string, unknown>;
    mode: string;
    authorizedRunId?: string;
  };
}

export interface NativeUiDeps {
  readonly root?: string;
  readonly env?: NodeJS.ProcessEnv;
  readonly getUid?: () => number;
  readonly spawn?: (
    command: string,
    args: readonly string[],
    options?: { cwd?: string; env?: NodeJS.ProcessEnv; timeout?: number; capture?: boolean },
  ) => { status: number | null; stdout?: string; stderr?: string };
  readonly sessionHostIdentity?: (executable: string) => Record<string, unknown>;
  readonly runNativeCase?: (
    target: string,
    report: string,
    visible: boolean,
    selected: string | undefined,
    deepScrollSize?: number,
  ) => void;
  readonly buildFixture?: (tmpDir: string) => string;
  readonly log?: (message: string) => void;
}

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

function defaultSpawn(
  command: string,
  args: readonly string[],
  options: { cwd?: string; env?: NodeJS.ProcessEnv; timeout?: number; capture?: boolean } = {},
): { status: number | null; stdout: string; stderr: string } {
  const result = spawnSync(command, [...args], {
    cwd: options.cwd,
    env: options.env,
    timeout: options.timeout,
    encoding: 'utf8',
    stdio: options.capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
  });
  if (result.error) throw result.error;
  return { status: result.status, stdout: result.stdout ?? '', stderr: result.stderr ?? '' };
}

export function checkSelectedReport(result: NativeUiReport, runId: string, selected: string): void {
  assert(selected in CASE_NAMES, 'Unknown targeted native test');
  assert(result.runId === runId, 'Native UI report belongs to an older run');
  assert(result.testCase === selected, `Expected testCase=${selected}, got ${result.testCase}`);
  assert(result.passed === true, JSON.stringify(result.domCases));
  assert(Array.isArray(result.cases) && result.cases.length === 0, 'Targeted report must have empty cases');
  assert(
    Array.isArray(result.domCases) && result.domCases.length === 1 && result.domCases[0].name === CASE_NAMES[selected],
    `Unexpected domCases: ${JSON.stringify(result.domCases)}`,
  );
  const item = result.domCases[0];
  assert(item.passed === true && Array.isArray(item.samples) && item.samples.length > 0, 'Targeted case missing samples');
}

export function checkReport(result: NativeUiReport, runId: string, visible: boolean): void {
  assert(result.runId === runId, 'Native UI report belongs to an older run');
  assert(result.passed === true, 'Native regression failed');
  assert(Array.isArray(result.cases) && result.cases.length > 0, 'Native geometry cases missing');
  assert(Array.isArray(result.domCases) && result.domCases.length > 0, 'Native/DOM cases missing');
  for (const item of [...result.cases, ...result.domCases]) {
    assert(item.passed === true, `${item.name}: ${item.error ?? 'failed'}`);
  }
  if (visible) {
    const presentation = result.visiblePacedPresentation;
    assert(presentation !== undefined, 'visiblePacedPresentation missing');
    assert(presentation.enabled === true, 'visiblePacedPresentation.enabled must be true');
    assert(presentation.programmaticVisibleResizeObserved === true, 'programmaticVisibleResizeObserved must be true');
    assert(presentation.postPresentationSamples > 0, 'postPresentationSamples must be > 0');
    assert(presentation.observedLayerSamples > 0, 'observedLayerSamples must be > 0');
    assert(presentation.maxModelPresentationDelta <= 0.5, 'maxModelPresentationDelta must be <= 0.5');
    assert(presentation.visibleLiveResizeVerified === false, 'visibleLiveResizeVerified must be false');
  }
}

export function currentUid(getUid: () => number = () => (typeof process.getuid === 'function' ? process.getuid() : 0)): number {
  return getUid();
}

export function sessionHostIdentity(executable: string, deps: NativeUiDeps = {}): Record<string, unknown> {
  const exec = deps.spawn ?? defaultSpawn;
  const consoleUid = fs.statSync('/dev/console').uid;
  assert(consoleUid === currentUid(deps.getUid), 'Run in the foreground macOS test login session');
  assert(fs.existsSync(executable) && fs.statSync(executable).isFile(), 'Build and sign the isolated Nami UI Tests bundle first');
  const contentsDir = path.dirname(path.dirname(executable));
  const infoPath = path.join(contentsDir, 'Info.plist');
  const infoBytes = fs.readFileSync(infoPath);
  const plistJson = exec('/usr/bin/plutil', ['-convert', 'json', '-o', '-', infoPath], { capture: true });
  assert(plistJson.status === 0, 'Failed to read test bundle Info.plist');
  const parsed = JSON.parse(plistJson.stdout ?? '{}') as { CFBundleIdentifier?: string };
  assert(parsed.CFBundleIdentifier === 'dev.local.nami.ui-tests', 'Unexpected test bundle identifier');
  const bundleDir = path.dirname(contentsDir);
  return {
    consoleUid,
    bundle: fs.realpathSync(bundleDir),
    executableSha256: createHash('sha256').update(fs.readFileSync(executable)).digest('hex'),
    infoSha256: createHash('sha256').update(infoBytes).digest('hex'),
  };
}

export function checkCrossAppPermissionEvidence(result: NativeUiReport, mode: string): void {
  const samples = result.domCases[0]?.samples ?? [];
  assert(
    samples.some((sample) => sample.axAuthorized === (mode === 'full')),
    `Missing axAuthorized=${mode === 'full'} sample`,
  );
  if (mode === 'full') {
    assert(
      samples.some((sample) => sample.actualExternalPasteReceived === true),
      'Missing actualExternalPasteReceived sample',
    );
  } else {
    assert(
      samples.some(
        (sample) =>
          sample.pastePermissionDenied === true
          && sample.noPasteReceived === true
          && sample.freshIdentity === false,
      ),
      'Missing permission denial evidence sample',
    );
  }
}

export function checkSessionHost(
  executable: string,
  reportPath: string,
  mode: string,
  deps: NativeUiDeps = {},
): Record<string, unknown> {
  const exec = deps.spawn ?? defaultSpawn;
  const hostFn = deps.sessionHostIdentity ?? ((exe: string) => sessionHostIdentity(exe, deps));
  const uid = currentUid(deps.getUid);
  const production = exec('/usr/bin/pgrep', ['-u', String(uid), '-fx', '/Applications/Nami.app/Contents/MacOS/nami'], {
    capture: true,
  });
  assert(
    production.status === 1,
    'Quit the production Nami in the dedicated test login session before running this check',
  );
  const host = hostFn(executable);
  const verified = exec('/usr/bin/codesign', ['--verify', '--deep', '--strict', String(host.bundle)]);
  assert(verified.status === 0, 'codesign verification failed for test bundle');
  if (mode === 'full') {
    return { host, mode };
  }
  const authorizedPath = path.join(path.dirname(reportPath), 'native-ui-cross-app-full-report.json');
  assert(fs.existsSync(authorizedPath), 'Run full successfully before revoking the isolated host permission');
  const previous = JSON.parse(fs.readFileSync(authorizedPath, 'utf8')) as NativeUiReport;
  assert(Boolean(previous.runId), 'Missing authorized run identity');
  checkSelectedReport(previous, previous.runId, 'cross-app');
  checkCrossAppPermissionEvidence(previous, 'full');
  assert(
    JSON.stringify(previous.permissionPair) === JSON.stringify({ host, mode: 'full' }),
    'Use the same prebuilt bundle and test login as full; do not rebuild or re-sign',
  );
  return { host, mode, authorizedRunId: previous.runId };
}

function launchServicesHost(bundle: string, env: NodeJS.ProcessEnv, deps: NativeUiDeps = {}) {
  const root = deps.root ?? ROOT;
  const exec = deps.spawn ?? defaultSpawn;
  const command = ['/usr/bin/open', '-n', '-W'];
  for (const key of [
    'NAMI_UI_TEST_CASE',
    'NAMI_UI_TEST_CROSS_APP',
    'NAMI_UI_TEST_FIXTURE',
    'NAMI_UI_TEST_REPORT',
    'NAMI_UI_TEST_RUN_ID',
    'NAMI_UI_TEST_VISIBLE',
  ]) {
    command.push('--env', `${key}=${env[key] ?? ''}`);
  }
  return exec(command[0], [...command.slice(1), bundle], { cwd: root, timeout: 90_000 });
}

function runUntrustedHost(target: string, env: NodeJS.ProcessEnv, deps: NativeUiDeps = {}) {
  const root = deps.root ?? ROOT;
  const exec = deps.spawn ?? defaultSpawn;
  const build = exec(
    'npm',
    [
      'run',
      'tauri',
      '--',
      'build',
      '--features',
      'ui-tests',
      '--config',
      path.join(root, 'tests/native/tauri.ui-tests-denial.conf.json'),
    ],
    { cwd: root, env: { ...env, CARGO_TARGET_DIR: target } },
  );
  assert(build.status === 0, 'Untrusted denial host build failed');
  return launchServicesHost(path.join(target, 'release/bundle/macos/Nami UI Denial Tests.app'), env, deps);
}

export function runNativeCase(
  target: string,
  reportPath: string,
  visible: boolean,
  selected: string | undefined,
  deepScrollSize?: number,
  deps: NativeUiDeps = {},
): void {
  const root = deps.root ?? ROOT;
  const baseEnv = deps.env ?? process.env;
  const exec = deps.spawn ?? defaultSpawn;
  const log = deps.log ?? ((msg: string) => console.log(msg));
  const buildFixture = deps.buildFixture ?? ((dir: string) => buildCrossAppFixture(dir, root));

  const runId = randomUUID().replaceAll('-', '');
  const environment: NodeJS.ProcessEnv = {
    ...baseEnv,
    NAMI_UI_TEST_VISIBLE: visible ? '1' : '0',
    NAMI_UI_TEST_REPORT: reportPath,
    NAMI_UI_TEST_RUN_ID: runId,
  };
  if (deepScrollSize !== undefined) {
    environment.NAMI_UI_TEST_SCROLL_ROWS = String(deepScrollSize);
  }
  if (selected) {
    environment.NAMI_UI_TEST_CASE = selected;
    log(`Running native case: ${selected}`);
  }
  const executable = path.join(target, 'release/bundle/macos/Nami UI Tests.app/Contents/MacOS/nami');
  const mode = selected === 'cross-app' ? environment.NAMI_UI_TEST_CROSS_APP : undefined;
  const pairing = mode === 'full' || mode === 'denied' ? checkSessionHost(executable, reportPath, mode, deps) : undefined;
  const fixtureDir = selected === 'cross-app' ? fs.mkdtempSync(path.join(target, 'nami-cross-app-')) : undefined;
  let status: number | null;
  try {
    if (fixtureDir) {
      environment.NAMI_UI_TEST_FIXTURE = buildFixture(fixtureDir);
    }
    if (mode === 'denied-fresh') {
      status = runUntrustedHost(target, environment, deps).status;
    } else if (pairing !== undefined) {
      status = launchServicesHost(path.dirname(path.dirname(path.dirname(executable))), environment, deps).status;
    } else {
      status = exec(executable, [], { cwd: root, timeout: 90_000, env: environment }).status;
    }
  } finally {
    if (fixtureDir) fs.rmSync(fixtureDir, { recursive: true, force: true });
  }
  assert(fs.existsSync(reportPath), `Native test process did not produce its report: ${reportPath}`);
  const result = JSON.parse(fs.readFileSync(reportPath, 'utf8')) as NativeUiReport;
  if (selected) {
    checkSelectedReport(result, runId, selected);
  } else {
    checkReport(result, runId, visible);
  }
  assert(status === 0, `Native test process exited with ${status}`);

  if (deepScrollSize !== undefined) {
    const samples = result.domCases[0].samples ?? [];
    assert(
      JSON.stringify(samples.map((s) => s.phase)) === JSON.stringify(['head', 'tail', 'returned']),
      'Unexpected deep-scroll phases',
    );
    assert(
      samples.every((s) => s.mode === environment.NAMI_UI_TEST_SCROLL_MODE && s.fixtureRows === deepScrollSize),
      'Unexpected deep-scroll mode or row count',
    );
    const [head, tail, returned] = samples.map((s) => s.metrics as Record<string, unknown>);
    const headAnchor = head.anchor as { id: string; offset: number };
    const returnedAnchor = returned.anchor as { id: string; offset: number };
    assert(returnedAnchor.id === headAnchor.id && returned.scrollTop === 0, 'Did not return to head');
    assert(Math.abs(returnedAnchor.offset - headAnchor.offset) <= 1, 'Head anchor offset drifted');
    assert(head.firstPageRows === 50 && returned.maxContinuationInFlight === 1, 'Invalid pagination metrics');
    assert(
      (returned.matchedReturnAnchors as number) > 0 && returned.matchedReturnAnchors === tail.savedReturnAnchors,
      'Return anchors mismatch',
    );
    if (returned.mode === 'legacy') {
      assert(returned.matchedReturnAnchors === Math.floor(deepScrollSize / (head.firstPageRows as number)), 'Legacy anchor count mismatch');
      assert(returned.continuationRequests === tail.continuationRequests && !returned.newerRequests, 'Legacy sent newer requests');
    } else {
      assert(
        (tail.olderRequests as number) > 0 && (returned.newerRequests as number) > (tail.newerRequests as number),
        'Bounded scroll missing bidirectional requests',
      );
      assert(
        (returned.maxOrdinaryModels as number) > 0 && (returned.maxOrdinaryModels as number) <= 250,
        'Bounded ordinary resident cap exceeded',
      );
    }
    assert(
      (returned.maxSampledDom as number) > 0 && (returned.maxSampledDom as number) < (head.firstPageRows as number),
      'DOM row virtualization failed',
    );
  }
  if (pairing !== undefined && mode) {
    checkCrossAppPermissionEvidence(result, mode);
    const hostFn = deps.sessionHostIdentity ?? ((exe: string) => sessionHostIdentity(exe, deps));
    assert(
      JSON.stringify(hostFn(executable)) === JSON.stringify(pairing.host),
      'Test bundle or console account changed during the run',
    );
    result.permissionPair = pairing as NativeUiReport['permissionPair'];
    fs.writeFileSync(reportPath, `${JSON.stringify(result, null, 2)}\n`, 'utf8');
  }
  for (const item of [...result.cases, ...result.domCases]) {
    log(`PASS ${item.name} (${item.samples?.length ?? 0} samples)`);
  }
  log(`Native UI report: ${reportPath}\nScope: ${result.scope ?? ''}`);
}

export function runNativeUi(deps: NativeUiDeps = {}): void {
  const root = deps.root ?? ROOT;
  const env = deps.env ?? process.env;
  const exec = deps.spawn ?? defaultSpawn;
  const log = deps.log ?? ((msg: string) => console.log(msg));
  const runCase =
    deps.runNativeCase
    ?? ((target, report, visible, selected, deepScrollSize) =>
      runNativeCase(target, report, visible, selected, deepScrollSize, deps));

  const target = path.join(root, 'src-tauri/target/ui-tests');
  fs.mkdirSync(target, { recursive: true });
  const visible = env.NAMI_UI_TEST_VISIBLE === '1';
  let defaultReport = path.join(target, visible ? 'native-ui-visible-report.json' : 'native-ui-report.json');
  const smoke = env.NAMI_UI_TEST_SMOKE === '1';
  const selectedCase = env.NAMI_UI_TEST_CASE;
  let scrollMode: string | undefined;
  if (selectedCase === 'clipboard-deep-scroll') {
    scrollMode = env.NAMI_UI_TEST_SCROLL_MODE;
    assert(scrollMode === 'legacy' || scrollMode === 'bounded', 'Select legacy or bounded explicitly before building');
  }
  const crossMode = env.NAMI_UI_TEST_CROSS_APP;
  assert(
    !(smoke && (crossMode === 'full' || crossMode === 'denied')),
    'Run full and denied as targeted checks on the same prebuilt host',
  );
  const targetedExternal =
    selectedCase === 'cross-app' && (crossMode === 'full' || crossMode === 'denied' || crossMode === 'denied-fresh');
  if (smoke || !targetedExternal) {
    const build = exec(
      'npm',
      [
        'run',
        'tauri',
        '--',
        'build',
        '--features',
        'ui-tests',
        '--config',
        path.join(root, 'tests/native/tauri.ui-tests.conf.json'),
      ],
      { cwd: root, env: { ...env, CARGO_TARGET_DIR: target } },
    );
    assert(build.status === 0, 'Native UI test bundle build failed');
  }
  const cases: Array<readonly [string | undefined, boolean]> = smoke
    ? [...SMOKE_CASES]
    : [[selectedCase, visible]];
  if (smoke && env.NAMI_UI_TEST_CROSS_APP) {
    cases.push(['cross-app', true]);
  }
  for (const [selected, caseVisible] of cases) {
    if (selected === 'clipboard-deep-scroll') {
      for (const size of [1000, 5000, 10000]) {
        const report = path.join(target, `native-ui-deep-scroll-${scrollMode}-${size}.json`);
        runCase(target, report, caseVisible, selected, size);
      }
      continue;
    }
    if (smoke) {
      defaultReport = path.join(target, `native-ui-smoke-${selected}-report.json`);
    } else if (selected === 'clipboard-capture-burst' || selected === 'clipboard-image-index') {
      const baseline = env.NAMI_UI_TEST_CAPTURE_BASELINE === '1' ? '-baseline' : '';
      defaultReport = path.join(target, `native-ui-${selected}${baseline}-report.json`);
    } else if (selected === 'cross-app') {
      assert(
        crossMode === 'selection' || crossMode === 'full' || crossMode === 'denied' || crossMode === 'denied-fresh',
        'Explicit cross-app mode required',
      );
      defaultReport = path.join(target, `native-ui-cross-app-${crossMode}-report.json`);
    }
    runCase(target, defaultReport, caseVisible, selected);
  }
  log('OS mouse live-resize and material/remote-content visual quality remain unverified.');
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.platform !== 'darwin') {
    console.error('macOS graphical session required');
    process.exit(1);
  }
  try {
    runNativeUi();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
