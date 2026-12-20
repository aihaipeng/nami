import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  BUNDLE_ID,
  CliExit,
  INSTALLED,
  main,
  PRODUCT,
  ROOT,
  setup,
} from '../../tools/local-app.ts';

function withTempDir(fn: (dir: string) => void): void {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-local-app-test-'));
  try {
    fn(dir);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

describe('tools/local-app.ts', () => {
  it('setup keeps existing identity', () => {
    withTempDir((tmpDir) => {
      const config = path.join(tmpDir, '.nami-signing-identity');
      const fingerprint = 'A'.repeat(40);
      fs.writeFileSync(config, fingerprint, 'utf8');
      const calls: Array<{ command: string; args: readonly string[] }> = [];
      setup({
        root: tmpDir,
        run: (command, args) => {
          calls.push({ command, args });
          return { status: 0, stdout: fingerprint, stderr: '' };
        },
        log: () => {},
      });
      expect(fs.readFileSync(config, 'utf8')).toBe(fingerprint);
      expect(calls).toEqual([{ command: 'security', args: ['find-identity', '-p', 'codesigning'] }]);
    });
  });

  it.each(['invalid', 'A'.repeat(40)])('setup never replaces unavailable configured identity (%s)', (fingerprint) => {
    withTempDir((tmpDir) => {
      const config = path.join(tmpDir, '.nami-signing-identity');
      fs.writeFileSync(config, fingerprint, 'utf8');
      expect(() =>
        setup({
          root: tmpDir,
          run: () => ({ status: 0, stdout: '', stderr: '' }),
          log: () => {},
        }),
      ).toThrow();
      expect(fs.readFileSync(config, 'utf8')).toBe(fingerprint);
    });
  });

  it.each([
    [1, true],
    [1, false],
    [2, true],
  ] as const)('setup reuses existing certificate or refuses ambiguity (%i certs, key=%s)', (certCount, hasKey) => {
    withTempDir((tmpDir) => {
      const fingerprint = 'A'.repeat(40);
      const calls: Array<{ command: string; args: readonly string[] }> = [];
      const config = path.join(tmpDir, '.nami-signing-identity');
      const runFn = () =>
        setup({
          root: tmpDir,
          run: (command, args) => {
            calls.push({ command, args });
            if (command === 'security' && args[0] === 'default-keychain') {
              return { status: 0, stdout: '  "/tmp/synthetic.keychain"\n', stderr: '' };
            }
            if (command === '/usr/bin/openssl' && args[0] === 'x509') {
              return { status: 0, stdout: `sha1 Fingerprint=${Array(20).fill('AA').join(':')}`, stderr: '' };
            }
            expect(command).toBe('security');
            expect(args).toEqual(['find-identity', '-p', 'codesigning']);
            return { status: 0, stdout: hasKey ? fingerprint : '', stderr: '' };
          },
          spawnRaw: () => ({
            status: 0,
            stdout: Buffer.from('-----BEGIN CERTIFICATE-----\n'.repeat(certCount), 'utf8'),
            stderr: Buffer.alloc(0),
          }),
          log: () => {},
        });

      if (certCount === 1 && hasKey) {
        runFn();
        expect(fs.readFileSync(config, 'utf8').trim()).toBe(fingerprint);
        if (process.platform !== 'win32') {
          expect(fs.statSync(config).mode & 0o777).toBe(0o600);
        }
      } else {
        expect(runFn).toThrow();
        expect(fs.existsSync(config)).toBe(false);
      }
      for (const call of calls) {
        expect(call.args).not.toContain('import');
        expect(call.args).not.toContain('req');
      }
    });
  });

  it.each(['win32', 'linux'] as const)('CLI refuses non-macOS platform %s', (platform) => {
    for (const mode of ['setup', 'build', 'install']) {
      let message = '';
      try {
        main([mode], {
          platform,
          identityFn: () => {
            throw new Error('Must not access local signing on another platform');
          },
        });
      } catch (error) {
        if (error instanceof CliExit) message = String(error.code);
        else throw error;
      }
      expect(message).toContain('require macOS');
    }
  });

  it('repository name is lowercase and app name is preserved', () => {
    const pkg = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')) as {
      name: string;
      repository: { type: string; url: string };
    };
    const tauri = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8')) as {
      productName: string;
      identifier: string;
    };
    expect(pkg.name).toBe('nami');
    expect(pkg.repository).toEqual({ type: 'git', url: 'https://github.com/aihaipeng/nami.git' });
    const cargo = fs.readFileSync(path.join(ROOT, 'src-tauri/Cargo.toml'), 'utf8');
    expect(cargo).toContain('name = "nami"');
    expect(cargo).toContain('repository = "https://github.com/aihaipeng/nami.git"');
    expect(tauri.productName).toBe('Nami');
    expect(tauri.identifier).toBe(BUNDLE_ID);
    expect(BUNDLE_ID).toBe('dev.local.nami');
    expect(path.basename(PRODUCT)).toBe('Nami.app');
    expect(path.basename(INSTALLED)).toBe('Nami.app');
  });
});
