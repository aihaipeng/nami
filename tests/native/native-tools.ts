/** Verify isolated macOS developer tools: icon exporter, SVG invariants, and resource sampler. */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const MANIFEST = path.join(ROOT, 'src-tauri/Cargo.toml');

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

function checkIconExport(): void {
  const cases: ReadonlyArray<readonly [string, number]> = [
    ['reference', 17],
    ['symbols', 12],
    ['tray', 1],
  ];
  const trayRef = fs.readFileSync(path.join(ROOT, 'src-tauri/icons/tray-icon.png'));
  for (const [mode, expectedCount] of cases) {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), `nami-icons-${mode}-`));
    try {
      const result = spawnSync(
        'cargo',
        [
          'run',
          '--manifest-path',
          MANIFEST,
          '--features',
          'ui-tests',
          '--bin',
          'export-history-icons',
          '--',
          `--${mode}`,
          '--output',
          tmpDir,
        ],
        { cwd: ROOT, stdio: 'inherit', timeout: 180_000 },
      );
      if (result.error) throw result.error;
      assert(result.status === 0, `export-history-icons --${mode} failed`);
      const icons = fs.readdirSync(tmpDir).filter((name) => name.endsWith('.png'));
      assert(icons.length === expectedCount, `Expected ${expectedCount} ${mode} icons, got ${icons.length}`);
      for (const name of icons) {
        const data = fs.readFileSync(path.join(tmpDir, name));
        if (name === 'reference-nami.png') {
          assert(data.equals(trayRef), 'History fallback must use the menu N');
          assert(data.equals(fs.readFileSync(path.join(ROOT, 'src/assets/history', name))), 'History fallback is stale');
        }
        if (mode === 'tray') {
          assert(data.equals(trayRef), 'Exported tray icon does not match src-tauri/icons/tray-icon.png');
        }
        assert(
          data.subarray(0, 8).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])),
          `${name} is not a PNG`,
        );
        assert(data.readUInt32BE(16) === 48 && data.readUInt32BE(20) === 48, `${name} is not 48x48`);
      }
      console.log(`PASS export-history-icons --${mode} (${icons.length} icons)`);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  }
}

function checkNamiArtwork(): void {
  function artwork(file: string, count: number) {
    const svg = fs.readFileSync(path.join(ROOT, file), 'utf8');
    assert(!/<text[\s>]|font-/i.test(svg), `${file} must not depend on fonts`);
    const paths = [...svg.matchAll(/<path\b([^>]*)>/g)].map(([, attrs]) => {
      const d = /\bd="([^"]+)"/.exec(attrs)?.[1];
      assert(d, `${file} path missing d attribute`);
      return { d, attrs };
    });
    assert(paths.length === count, `${file} expected ${count} outline paths, got ${paths.length}`);
    return { svg, paths };
  }

  const reference = 'src/assets/history/reference';
  const app = artwork('src-tauri/icons/app-icon.svg', 2);
  const menu = artwork(`${reference}/nami-menu-mark.svg`, 1);
  const wordmark = artwork(`${reference}/nami-wordmark.svg`, 4);
  const toolbar = artwork(`${reference}/toolbar-nami-wordmark.svg`, 4);
  assert(app.svg.includes('<linearGradient id="bg"') && app.svg.includes('fill="url(#bg)"'), 'App icon must have the matte Flow background');
  assert(app.paths[1].attrs.includes('fill="url(#n)"'), 'App N must use the satin white gradient');
  assert(menu.paths[0].attrs.includes('fill="#FFFFFF"'), 'Menu N must be a white template');
  for (const mark of [wordmark, toolbar]) {
    assert(mark.svg.includes('viewBox="-10 -10 320 120"'), 'Flow wordmark proportions changed');
    assert(mark.svg.includes('fill="#FFFFFF"'), 'Flow wordmark must be a white mask');
  }
  assert(toolbar.svg.includes('fill-opacity="0.81"'), 'Toolbar wordmark opacity changed');
  assert(toolbar.paths[0].d !== wordmark.paths[0].d, 'Toolbar must use the lighter N outline');
  assert(
    app.paths[1].d === menu.paths[0].d && menu.paths[0].d === wordmark.paths[0].d,
    'Flow N outline drifted between app icon, menu template, and brand wordmark',
  );
  console.log('PASS Nami artwork shares the Flow N without runtime fonts');
}

function checkResourceSampler(): void {
  const build = spawnSync(
    'cargo',
    ['build', '--manifest-path', MANIFEST, '--features', 'ui-tests', '--bin', 'macos-resource-sample'],
    {
      cwd: ROOT,
      stdio: 'inherit',
      timeout: 180_000,
    },
  );
  if (build.error) throw build.error;
  assert(build.status === 0, 'macos-resource-sample build failed');
  const exe = path.join(ROOT, 'src-tauri/target/debug/macos-resource-sample');
  const pid = String(process.pid);
  const okRun = spawnSync(exe, [pid, pid], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  if (okRun.error) throw okRun.error;
  assert(okRun.status === 0, `macos-resource-sample failed: ${okRun.stderr}`);
  const sample = JSON.parse(okRun.stdout) as {
    attributed_footprint_bytes: number;
    processes: Array<{ footprint_bytes: number; start_abstime: number }>;
  };
  assert(sample.processes.length === 1, 'Expected deduplicated single process');
  assert(sample.attributed_footprint_bytes === sample.processes[0].footprint_bytes, 'Footprint mismatch');
  assert(sample.attributed_footprint_bytes > 0, 'Expected positive footprint');
  assert(sample.processes[0].start_abstime > 0, 'Expected positive start_abstime');

  for (const invalid of ['0', '-1', 'abc', '2147483647']) {
    const bad = spawnSync(exe, [pid, invalid], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
    if (bad.error) throw bad.error;
    assert(bad.status !== 0 && bad.stdout === '', `Expected non-zero exit and empty stdout for ${invalid}`);
  }
  console.log('PASS macos-resource-sample deduplicates PIDs and never publishes partial samples');
}

export function runNativeTools(): void {
  if (process.platform !== 'darwin') {
    throw new Error('macOS AppKit/libproc required');
  }
  checkIconExport();
  checkNamiArtwork();
  checkResourceSampler();
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    runNativeTools();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
