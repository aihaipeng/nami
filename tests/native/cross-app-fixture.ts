/** Build and self-test the isolated cross-app AppKit fixture (macOS only). */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

function readPlistExecutable(plistPath: string): string {
  const result = spawnSync('/usr/bin/plutil', ['-convert', 'json', '-o', '-', plistPath], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`Failed to read plist ${plistPath}: ${result.stderr}`);
  }
  const parsed = JSON.parse(result.stdout) as { CFBundleExecutable?: unknown };
  if (typeof parsed.CFBundleExecutable !== 'string') {
    throw new Error(`Missing CFBundleExecutable in ${plistPath}`);
  }
  return parsed.CFBundleExecutable;
}

export function buildCrossAppFixture(tmpDir: string, root: string = ROOT): string {
  const target = path.join(root, 'src-tauri/target/cross-app-fixture');
  const nativeDir = path.join(root, 'tests/native');
  const contents = path.join(tmpDir, 'Nami Cross-App Fixture.app', 'Contents');
  fs.mkdirSync(path.join(contents, 'MacOS'), { recursive: true });
  const plistPath = path.join(nativeDir, 'CrossAppFixture.Info.plist');
  fs.copyFileSync(plistPath, path.join(contents, 'Info.plist'));
  const executableName = readPlistExecutable(plistPath);
  const executable = path.join(contents, 'MacOS', executableName);

  const buildResult = spawnSync(
    'cargo',
    [
      'build',
      '--locked',
      '--manifest-path',
      path.join(root, 'src-tauri/Cargo.toml'),
      '--target-dir',
      target,
      '--features',
      'cross-app-fixture',
      '--bin',
      executableName,
    ],
    {
      cwd: root,
      env: { ...process.env, CARGO_PROFILE_DEV_DEBUG: '0' },
      stdio: 'inherit',
      timeout: 300_000,
    },
  );
  if (buildResult.error) throw buildResult.error;
  if (buildResult.status !== 0) {
    throw new Error(`cross-app-fixture build failed with exit code ${buildResult.status}`);
  }
  fs.copyFileSync(path.join(target, 'debug', executableName), executable);
  return executable;
}

export function runCrossAppFixtureSelfTest(): void {
  if (process.platform !== 'darwin') {
    throw new Error('AppKit fixture requires macOS');
  }
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-cross-app-self-test-'));
  try {
    const executable = buildCrossAppFixture(tmpDir);
    const result = spawnSync(executable, ['--self-test'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 15_000,
    });
    if (result.error) throw result.error;
    if (result.status !== 0) {
      throw new Error(result.stderr || `cross-app-fixture exited with ${result.status}`);
    }
    if (!result.stdout.startsWith('PASS: isolated copy, replacement paste, empty copy/paste')) {
      throw new Error(`Unexpected self-test output: ${result.stdout}`);
    }
    console.log(result.stdout.trim());
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    runCrossAppFixtureSelfTest();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
