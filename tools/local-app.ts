/** Build/install the local app with a certificate-pinned identity on macOS, or local install + shortcut on Windows. */
import { spawnSync, type SpawnSyncReturns } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
export const PRODUCT = path.join(ROOT, 'src-tauri/target/release/bundle/macos/Nami.app');
export const INSTALLED = '/Applications/Nami.app';
export const WINDOWS_PRODUCT = path.join(ROOT, 'src-tauri/target/release/nami.exe');
export const WINDOWS_INSTALLED = path.join(
  process.env.LOCALAPPDATA ?? path.join(os.homedir(), 'AppData', 'Local'),
  'Programs',
  'Nami',
  'Nami.exe',
);
export const BUNDLE_ID = 'com.namipaste.nami';
const LEGACY_BUNDLE_ID = 'dev.local.nami';

export interface RunResult {
  readonly status: number | null;
  readonly stdout: string;
  readonly stderr: string;
}

export interface LocalAppDeps {
  readonly root?: string;
  readonly product?: string;
  readonly installed?: string;
  readonly platform?: NodeJS.Platform;
  readonly run?: (command: string, args: readonly string[], options?: { cwd?: string; capture?: boolean }) => RunResult;
  readonly spawnRaw?: (
    command: string,
    args: readonly string[],
    options?: { cwd?: string; encoding?: 'buffer' | 'utf8' },
  ) => { status: number | null; stdout: Buffer; stderr: Buffer };
  readonly sleepMs?: (ms: number) => void;
  readonly kill?: (pid: number, signal?: NodeJS.Signals | number) => void;
  readonly log?: (message: string) => void;
  readonly identityFn?: () => string;
}

export function run(
  command: string,
  args: readonly string[],
  options: { cwd?: string; capture?: boolean } = {},
): RunResult {
  const capture = options.capture ?? false;
  const resolvedCommand = process.platform === 'win32' && command === 'npm' ? 'npm.cmd' : command;
  const result: SpawnSyncReturns<string> = spawnSync(resolvedCommand, [...args], {
    cwd: options.cwd,
    encoding: 'utf8',
    shell: process.platform === 'win32' && resolvedCommand.endsWith('.cmd'),
    stdio: capture ? ['ignore', 'pipe', 'pipe'] : 'inherit',
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    const detail = capture && result.stderr ? `: ${result.stderr.trim()}` : '';
    throw new Error(`Command failed (${result.status}): ${command} ${args.join(' ')}${detail}`);
  }
  return {
    status: result.status,
    stdout: result.stdout ?? '',
    stderr: result.stderr ?? '',
  };
}

function defaultSpawnRaw(
  command: string,
  args: readonly string[],
  options: { cwd?: string } = {},
): { status: number | null; stdout: Buffer; stderr: Buffer } {
  const result = spawnSync(command, [...args], {
    cwd: options.cwd,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (result.error) throw result.error;
  return {
    status: result.status,
    stdout: result.stdout ?? Buffer.alloc(0),
    stderr: result.stderr ?? Buffer.alloc(0),
  };
}

function defaultSleepMs(ms: number): void {
  const sab = new SharedArrayBuffer(4);
  Atomics.wait(new Int32Array(sab), 0, 0, ms);
}

export function readPlistBundleId(plistPath: string, exec = run): string {
  const output = exec('/usr/bin/plutil', ['-convert', 'json', '-o', '-', plistPath], { capture: true }).stdout;
  const parsed = JSON.parse(output) as { CFBundleIdentifier?: unknown };
  if (typeof parsed.CFBundleIdentifier !== 'string') {
    throw new Error(`Missing CFBundleIdentifier in ${plistPath}`);
  }
  return parsed.CFBundleIdentifier;
}

export function identity(deps: LocalAppDeps = {}): string {
  const root = deps.root ?? ROOT;
  const exec = deps.run ?? run;
  const fingerprint = fs.readFileSync(path.join(root, '.nami-signing-identity'), 'utf8').trim();
  if (!/^[0-9A-Fa-f]{40}$/.test(fingerprint)) {
    throw new Error('Invalid local signing identity');
  }
  const identities = exec('security', ['find-identity', '-p', 'codesigning'], { capture: true }).stdout;
  if (!identities.toUpperCase().includes(fingerprint.toUpperCase())) {
    throw new Error('Restore the original Nami certificate and private key; identity is unavailable');
  }
  return fingerprint;
}

export function setup(deps: LocalAppDeps = {}): void {
  const root = deps.root ?? ROOT;
  const exec = deps.run ?? run;
  const spawnRaw = deps.spawnRaw ?? defaultSpawnRaw;
  const log = deps.log ?? ((msg: string) => console.log(msg));
  const config = path.join(root, '.nami-signing-identity');
  if (fs.existsSync(config)) {
    identity({ root, run: exec });
    log('Nami fixed local signing identity is available.');
    return;
  }
  const keychain = exec('security', ['default-keychain', '-d', 'user'], { capture: true }).stdout.trim().replace(/^"+|"+$/g, '');
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-certificate-'));
  try {
    const certificate = path.join(directory, 'certificate.pem');
    const found = spawnRaw('security', ['find-certificate', '-a', '-c', 'Nami Local Development', '-p', keychain]);
    fs.writeFileSync(certificate, found.stdout);
    if (found.stdout.length === 0) {
      const settings = path.join(directory, 'signing.cnf');
      fs.writeFileSync(
        settings,
        '[req]\ndistinguished_name = name\n[name]\n[signing]\n'
          + 'basicConstraints = critical,CA:false\nkeyUsage = critical,digitalSignature\n'
          + 'extendedKeyUsage = critical,codeSigning\n',
        'utf8',
      );
      const key = path.join(directory, 'Nami Local Development.key');
      exec(
        '/usr/bin/openssl',
        [
          'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '3650',
          '-subj', '/CN=Nami Local Development/O=Nami Local Development',
          '-keyout', key, '-out', certificate, '-extensions', 'signing', '-config', settings,
        ],
        { capture: true },
      );
      fs.chmodSync(key, 0o600);
      exec('security', ['import', key, '-k', keychain, '-T', '/usr/bin/codesign']);
      exec('security', ['import', certificate, '-k', keychain]);
    }
    const certText = fs.readFileSync(certificate, 'utf8');
    const certCount = certText.split('BEGIN CERTIFICATE').length - 1;
    if (certCount !== 1) {
      throw new Error('Multiple Nami certificates found; automatic selection stopped');
    }
    const output = exec('/usr/bin/openssl', ['x509', '-in', certificate, '-noout', '-fingerprint', '-sha1'], {
      capture: true,
    }).stdout;
    const eqIndex = output.indexOf('=');
    const fingerprint = (eqIndex === -1 ? '' : output.slice(eqIndex + 1)).trim().replaceAll(':', '');
    if (!/^[0-9A-Fa-f]{40}$/.test(fingerprint)) {
      throw new Error('Invalid certificate fingerprint');
    }
    const identities = exec('security', ['find-identity', '-p', 'codesigning'], { capture: true }).stdout;
    if (!identities.toUpperCase().includes(fingerprint.toUpperCase())) {
      throw new Error('Restore the original certificate and private key; no replacement will be generated');
    }
    const fd = fs.openSync(config, 'wx', 0o600);
    try {
      fs.writeFileSync(fd, `${fingerprint}\n`, 'utf8');
    } finally {
      fs.closeSync(fd);
    }
  } finally {
    fs.rmSync(directory, { recursive: true, force: true });
  }
  log('Nami local signing identity pinned. Keep the original certificate and private key in Keychain.');
}

export function requirement(app: string, exec = run): string {
  const result = exec('codesign', ['-d', '-r-', app], { capture: true });
  const lines = `${result.stdout}\n${result.stderr}`.split(/\r?\n/);
  for (const raw of lines) {
    const stripped = raw.startsWith('# ') ? raw.slice(2) : raw;
    if (stripped.startsWith('designated => ')) {
      return stripped.slice('designated => '.length);
    }
  }
  throw new Error('Unable to inspect the application signing requirement');
}

export function verify(app: string, fingerprint: string, exec = run): void {
  if (readPlistBundleId(path.join(app, 'Contents/Info.plist'), exec) !== BUNDLE_ID) {
    throw new Error('Unexpected application bundle identity');
  }
  exec('codesign', ['--verify', '--deep', '--strict', app]);
  const expected = `identifier "${BUNDLE_ID}" and certificate root = H"${fingerprint.toLowerCase()}"`;
  if (requirement(app, exec) !== expected) {
    throw new Error('Signing requirement must bind the Nami identifier and original certificate');
  }
  exec('codesign', ['--verify', '--strict', '-R', `=${expected}`, app]);
}

export function build(fingerprint: string, deps: LocalAppDeps = {}): void {
  const root = deps.root ?? ROOT;
  const exec = deps.run ?? run;
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-build-config-'));
  try {
    const config = path.join(directory, 'signing.json');
    fs.writeFileSync(config, JSON.stringify({ bundle: { macOS: { signingIdentity: fingerprint } } }), 'utf8');
    exec('npm', ['run', 'tauri', '--', 'build', '--bundles', 'app', '--config', config], { cwd: root });
  } finally {
    fs.rmSync(directory, { recursive: true, force: true });
  }
  verify(PRODUCT, fingerprint, exec);
}

export function running(exec = run, installed = INSTALLED): number[] {
  const result = exec('ps', ['-axo', 'pid=,comm='], { capture: true });
  const executable = path.join(installed, 'Contents/MacOS/nami');
  const pids: number[] = [];
  for (const line of result.stdout.split(/\r?\n/)) {
    const trimmed = line.trim();
    const match = /^(\d+)\s+(.*)$/.exec(trimmed);
    if (match && match[2] === executable) {
      pids.push(Number.parseInt(match[1], 10));
    }
  }
  return pids;
}

export function install(fingerprint: string, deps: LocalAppDeps = {}): void {
  const product = deps.product ?? PRODUCT;
  const installed = deps.installed ?? INSTALLED;
  const exec = deps.run ?? run;
  const spawnRaw = deps.spawnRaw ?? defaultSpawnRaw;
  const sleepMs = deps.sleepMs ?? defaultSleepMs;
  const kill = deps.kill ?? ((pid: number, signal?: NodeJS.Signals | number) => process.kill(pid, signal));
  const log = deps.log ?? ((msg: string) => console.log(msg));

  verify(product, fingerprint, exec);
  let installedBundleId: string | null = null;
  if (fs.existsSync(installed)) {
    installedBundleId = readPlistBundleId(path.join(installed, 'Contents/Info.plist'), exec);
    if (installedBundleId !== BUNDLE_ID && installedBundleId !== LEGACY_BUNDLE_ID) {
      throw new Error('The installed path belongs to a different app; replacement stopped');
    }
    if (installedBundleId === BUNDLE_ID) {
      const old = requirement(installed, exec);
      if (!old.includes('cdhash')) {
        exec('codesign', ['--verify', '--strict', '-R', `=${old}`, product]);
      }
    }
  }
  if (running(exec, installed).length > 0) {
    const quitId = installedBundleId ?? BUNDLE_ID;
    exec('osascript', ['-e', `tell application id "${quitId}" to quit`]);
    for (let i = 0; i < 30; i++) {
      if (running(exec, installed).length === 0) break;
      sleepMs(100);
    }
    for (const pid of running(exec, installed)) {
      kill(pid, 'SIGTERM');
    }
    for (let i = 0; i < 30; i++) {
      if (running(exec, installed).length === 0) break;
      sleepMs(100);
    }
    if (running(exec, installed).length > 0) {
      throw new Error('Nami did not exit; installation stopped');
    }
  }
  exec('ditto', [product, installed]);
  const now = new Date();
  fs.utimesSync(installed, now, now);
  verify(installed, fingerprint, exec);
  for (const app of [product, installed]) {
    const executable = path.join(app, 'Contents/MacOS/nami');
    const digest = createHash('sha256').update(fs.readFileSync(executable)).digest('hex');
    log(`${digest} ${executable}`);
  }
  const registry = '/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister';
  // A build-only bundle may already be absent from LaunchServices.
  spawnRaw(registry, ['-u', product]);
  exec(registry, ['-f', installed]);
  exec('open', [installed]);
}

export function buildWindows(deps: LocalAppDeps = {}): void {
  const root = deps.root ?? ROOT;
  const product = deps.product ?? WINDOWS_PRODUCT;
  const exec = deps.run ?? run;
  exec('npm', ['run', 'tauri', '--', 'build', '--no-bundle'], { cwd: root });
  if (!fs.existsSync(product)) {
    throw new Error(`Expected Windows release binary not found: ${product}`);
  }
}

export function installWindows(deps: LocalAppDeps = {}): void {
  const root = deps.root ?? ROOT;
  const product = deps.product ?? WINDOWS_PRODUCT;
  const installed = deps.installed ?? WINDOWS_INSTALLED;
  const exec = deps.run ?? run;
  const spawnRaw = deps.spawnRaw ?? defaultSpawnRaw;
  const sleepMs = deps.sleepMs ?? defaultSleepMs;
  const log = deps.log ?? ((msg: string) => console.log(msg));

  if (!fs.existsSync(product)) {
    throw new Error(`Build Nami first (missing ${product})`);
  }

  // Stop any running Nami instance so the installed executable can be replaced cleanly.
  spawnRaw('taskkill', ['/F', '/IM', path.basename(installed)]);
  spawnRaw('taskkill', ['/F', '/IM', path.basename(product)]);
  sleepMs(350);

  const installDir = path.dirname(installed);
  fs.mkdirSync(installDir, { recursive: true });
  fs.copyFileSync(product, installed);

  // Copy any sidecar ONNX Runtime / DirectML DLLs if present next to the built executable.
  const productDir = path.dirname(product);
  if (fs.existsSync(productDir)) {
    for (const entry of fs.readdirSync(productDir)) {
      if (/^(onnxruntime.*|directml)\.dll$/i.test(entry)) {
        fs.copyFileSync(path.join(productDir, entry), path.join(installDir, entry));
      }
    }
  }

  // Sync offline PP-OCRv5 models so installed Nami.exe uses accuracy-first OCR immediately.
  const ocrModelsSrc = path.join(root, 'src-tauri', 'resources', 'ocr-models');
  if (fs.existsSync(ocrModelsSrc)) {
    const ocrModelsDst = path.join(installDir, 'models', 'ocr');
    fs.mkdirSync(ocrModelsDst, { recursive: true });
    let synced = 0;
    for (const entry of fs.readdirSync(ocrModelsSrc)) {
      // Cross-platform: skip placeholder dotfiles such as .gitkeep tracked for Windows CI globs.
      if (entry.startsWith('.')) continue;
      const srcPath = path.join(ocrModelsSrc, entry);
      if (fs.statSync(srcPath).isFile()) {
        fs.copyFileSync(srcPath, path.join(ocrModelsDst, entry));
        synced += 1;
      }
    }
    if (synced > 0) {
      log(`OCR models synced (${synced} files): ${ocrModelsDst}`);
    }
  }

  const digest = createHash('sha256').update(fs.readFileSync(installed)).digest('hex');
  log(`${digest} ${installed}`);

  const desktopDir = path.join(os.homedir(), 'Desktop');
  if (fs.existsSync(desktopDir)) {
    const shortcutPath = path.join(desktopDir, 'Nami.lnk');
    const psEscape = (value: string) => value.replaceAll("'", "''");
    const script = [
      "$ws = New-Object -ComObject WScript.Shell;",
      `$s = $ws.CreateShortcut('${psEscape(shortcutPath)}');`,
      `$s.TargetPath = '${psEscape(installed)}';`,
      `$s.WorkingDirectory = '${psEscape(path.dirname(installed))}';`,
      `$s.IconLocation = '${psEscape(installed)},0';`,
      "$s.Description = 'Nami';",
      '$s.Save();',
    ].join(' ');
    exec('powershell', ['-NoProfile', '-NonInteractive', '-Command', script], { capture: true });
    log(`Shortcut updated: ${shortcutPath}`);
  }

  if (deps.run) {
    exec('cmd', ['/c', 'start', '', installed]);
  } else {
    // Launch via explorer.exe so Windows attaches Nami to the desktop session rather than
    // terminating it when the invoking shell/job exits.
    spawnRaw('explorer.exe', [installed]);
  }
  log(`Launched: ${installed}`);
}

export class CliExit extends Error {
  readonly code: number | string;
  constructor(code: number | string) {
    super(String(code));
    this.code = code;
  }
}

export function main(args: readonly string[] = process.argv.slice(2), deps: LocalAppDeps = {}): void {
  const platform = deps.platform ?? process.platform;
  if (args.length !== 1 || !['setup', 'build', 'install'].includes(args[0])) {
    throw new CliExit('Usage: node tools/local-app.ts setup|build|install');
  }
  if (platform === 'win32') {
    if (args[0] === 'setup') {
      throw new CliExit('Local certificate signing setup is macOS-only.');
    }
    if (args[0] === 'build') {
      buildWindows(deps);
    } else {
      installWindows(deps);
    }
    return;
  }
  if (platform !== 'darwin') {
    throw new CliExit(
      'Nami local build and install only support macOS and Windows '
        + '(local certificate signing and /Applications installation require macOS).',
    );
  }
  if (args[0] === 'setup') {
    setup(deps);
    return;
  }
  const fingerprint = (deps.identityFn ?? (() => identity(deps)))();
  if (args[0] === 'build') {
    build(fingerprint, deps);
  } else {
    install(fingerprint, deps);
  }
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
