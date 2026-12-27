/** Check synthetic bundles against the configured local signing identity (macOS only). */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { BUNDLE_ID, identity, requirement, run, verify } from '../../tools/local-app.ts';

function infoPlistXml(version: number): string {
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
    '<plist version="1.0">',
    '<dict>',
    '  <key>CFBundleIdentifier</key>',
    `  <string>${BUNDLE_ID}</string>`,
    '  <key>CFBundleExecutable</key>',
    '  <string>nami</string>',
    '  <key>CFBundlePackageType</key>',
    '  <string>APPL</string>',
    '  <key>CFBundleVersion</key>',
    `  <string>${version}</string>`,
    '</dict>',
    '</plist>',
    '',
  ].join('\n');
}

function expectThrows(fn: () => void, label: string): void {
  let threw = false;
  try {
    fn();
  } catch {
    threw = true;
  }
  if (!threw) {
    throw new Error(`Expected failure: ${label}`);
  }
}

export function runSigningCheck(): void {
  if (process.platform !== 'darwin') {
    throw new Error('macOS codesign required');
  }
  const fingerprint = identity();
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-signing-check-'));
  try {
    const apps: string[] = [];
    for (const version of [1, 2]) {
      const app = path.join(tmpDir, `version-${version}.app`);
      fs.mkdirSync(path.join(app, 'Contents/MacOS'), { recursive: true });
      fs.mkdirSync(path.join(app, 'Contents/Resources'), { recursive: true });
      const executable = path.join(app, 'Contents/MacOS/nami');
      fs.copyFileSync('/usr/bin/true', executable);
      fs.chmodSync(executable, 0o755);
      fs.writeFileSync(path.join(app, 'Contents/Resources/version'), String(version), 'utf8');
      fs.writeFileSync(path.join(app, 'Contents/Info.plist'), infoPlistXml(version), 'utf8');
      run('codesign', ['--force', '--sign', fingerprint, '--identifier', BUNDLE_ID, app]);
      verify(app, fingerprint);
      apps.push(app);
    }
    run('codesign', ['--verify', '--strict', '-R', `=${requirement(apps[0])}`, apps[1]]);
    run('codesign', ['--force', '--sign', '-', apps[1]]);
    expectThrows(() => verify(apps[1], fingerprint), 'ad-hoc signed bundle must fail verify');
    run('codesign', [
      '--force',
      '--sign',
      fingerprint,
      '--requirements',
      '=designated => identifier "com.namipaste.nami"',
      apps[1],
    ]);
    expectThrows(() => verify(apps[1], fingerprint), 'weakened requirement must fail verify');
    console.log('PASS signing identity accepts updates and rejects replacements');
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    runSigningCheck();
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
