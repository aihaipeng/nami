import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  BUNDLE_ID,
  CliExit,
  install,
  INSTALLED,
  main,
  PRODUCT,
  ROOT,
  setup,
} from '../../tools/local-app.ts';
import {
  convertModelWeightsToFp16,
  MODELS,
  sha256File,
  verifyFileSha256,
} from '../../tools/prepare-ocr-models.ts';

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

  it('CLI refuses linux platform', () => {
    for (const mode of ['setup', 'build', 'install']) {
      let message = '';
      try {
        main([mode], {
          platform: 'linux',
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

  it('CLI supports build on win32 without macOS signing', () => {
    withTempDir((tmpDir) => {
      const product = path.join(tmpDir, 'nami.exe');
      const calls: Array<{ command: string; args: readonly string[] }> = [];
      main(['build'], {
        platform: 'win32',
        root: tmpDir,
        product,
        identityFn: () => {
          throw new Error('Must not access macOS signing on win32');
        },
        run: (command, args) => {
          calls.push({ command, args });
          fs.writeFileSync(product, 'exe');
          return { status: 0, stdout: '', stderr: '' };
        },
      });
      expect(calls).toEqual([
        { command: 'npm', args: ['run', 'tauri', '--', 'build', '--no-bundle'] },
      ]);
    });
  });

  it('CLI install on win32 syncs OCR models alongside installed Nami.exe', () => {
    withTempDir((tmpDir) => {
      const product = path.join(tmpDir, 'target', 'nami.exe');
      const installed = path.join(tmpDir, 'Programs', 'Nami', 'Nami.exe');
      const modelsDir = path.join(tmpDir, 'src-tauri', 'resources', 'ocr-models');
      fs.mkdirSync(path.dirname(product), { recursive: true });
      fs.mkdirSync(modelsDir, { recursive: true });
      fs.writeFileSync(product, 'exe');
      fs.writeFileSync(path.join(modelsDir, '.gitkeep'), '');
      fs.writeFileSync(path.join(modelsDir, 'PP-OCRv5_mobile_det.onnx'), 'det');
      fs.writeFileSync(path.join(modelsDir, 'PP-OCRv5_server_rec_fp16.onnx'), 'rec');
      fs.writeFileSync(path.join(modelsDir, 'PP-OCRv5_server_rec_fp16.keys.txt'), 'a\n');

      main(['install'], {
        platform: 'win32',
        root: tmpDir,
        product,
        installed,
        sleepMs: () => {},
        spawnRaw: () => ({ status: 0, stdout: Buffer.alloc(0), stderr: Buffer.alloc(0) }),
        run: () => ({ status: 0, stdout: '', stderr: '' }),
        log: () => {},
      });

      const dstModels = path.join(path.dirname(installed), 'models', 'ocr');
      expect(fs.existsSync(path.join(dstModels, '.gitkeep'))).toBe(false);
      expect(fs.readFileSync(path.join(dstModels, 'PP-OCRv5_mobile_det.onnx'), 'utf8')).toBe('det');
      expect(fs.readFileSync(path.join(dstModels, 'PP-OCRv5_server_rec_fp16.onnx'), 'utf8')).toBe('rec');
      expect(fs.readFileSync(path.join(dstModels, 'PP-OCRv5_server_rec_fp16.keys.txt'), 'utf8')).toBe('a\n');
    });
  });

  it('installWindows copies DirectML.dll and onnxruntime sidecar DLLs next to Nami.exe', () => {
    withTempDir((tmpDir) => {
      const product = path.join(tmpDir, 'target', 'release', 'nami.exe');
      const installed = path.join(tmpDir, 'Programs', 'Nami', 'Nami.exe');
      fs.mkdirSync(path.dirname(product), { recursive: true });
      fs.writeFileSync(product, 'exe', 'utf8');
      fs.writeFileSync(path.join(path.dirname(product), 'DirectML.dll'), 'dml', 'utf8');
      fs.writeFileSync(path.join(path.dirname(product), 'onnxruntime.dll'), 'ort', 'utf8');
      fs.writeFileSync(path.join(path.dirname(product), 'unrelated.dll'), 'skip', 'utf8');

      main(['install'], {
        platform: 'win32',
        root: tmpDir,
        product,
        installed,
        sleepMs: () => {},
        spawnRaw: () => ({ status: 0, stdout: Buffer.alloc(0), stderr: Buffer.alloc(0) }),
        run: () => ({ status: 0, stdout: '', stderr: '' }),
        log: () => {},
      });

      const installDir = path.dirname(installed);
      expect(fs.readFileSync(path.join(installDir, 'DirectML.dll'), 'utf8')).toBe('dml');
      expect(fs.readFileSync(path.join(installDir, 'onnxruntime.dll'), 'utf8')).toBe('ort');
      expect(fs.existsSync(path.join(installDir, 'unrelated.dll'))).toBe(false);
    });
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
    expect(pkg.repository).toEqual({ type: 'git', url: 'https://github.com/atheboron/nami.git' });
    const cargo = fs.readFileSync(path.join(ROOT, 'src-tauri/Cargo.toml'), 'utf8');
    expect(cargo).toContain('name = "nami"');
    expect(cargo).toContain('repository = "https://github.com/atheboron/nami.git"');
    expect(tauri.productName).toBe('Nami');
    expect(tauri.identifier).toBe(BUNDLE_ID);
    expect(BUNDLE_ID).toBe('com.namipaste.nami');
    expect(path.basename(PRODUCT)).toBe('Nami.app');
    expect(path.basename(INSTALLED)).toBe('Nami.app');
  });

  it('install updates bundle top-level mtime after ditto and before lsregister -f', () => {
    withTempDir((tmpDir) => {
      const fingerprint = 'A'.repeat(40);
      const expectedReq = `identifier "${BUNDLE_ID}" and certificate root = H"${fingerprint.toLowerCase()}"`;
      const product = path.join(tmpDir, 'build/Nami.app');
      const installed = path.join(tmpDir, 'Applications/Nami.app');
      for (const app of [product, installed]) {
        fs.mkdirSync(path.join(app, 'Contents/MacOS'), { recursive: true });
        fs.writeFileSync(path.join(app, 'Contents/MacOS/nami'), 'bin', 'utf8');
      }
      const staleDate = new Date('2020-01-01T00:00:00Z');
      fs.utimesSync(installed, staleDate, staleDate);
      const staleMs = fs.statSync(installed).mtimeMs;

      const order: string[] = [];
      let mtimeAtRegister = 0;
      install(fingerprint, {
        product,
        installed,
        run: (command, args) => {
          if (command === '/usr/bin/plutil') {
            return { status: 0, stdout: JSON.stringify({ CFBundleIdentifier: BUNDLE_ID }), stderr: '' };
          }
          if (command === 'codesign') {
            if (args[0] === '-d') {
              return { status: 0, stdout: `designated => ${expectedReq}\n`, stderr: '' };
            }
            return { status: 0, stdout: '', stderr: '' };
          }
          if (command === 'ps') {
            return { status: 0, stdout: '', stderr: '' };
          }
          if (command === 'ditto') {
            order.push('ditto');
            return { status: 0, stdout: '', stderr: '' };
          }
          if (command.endsWith('/lsregister') && args[0] === '-f') {
            order.push('lsregister -f');
            mtimeAtRegister = fs.statSync(installed).mtimeMs;
            return { status: 0, stdout: '', stderr: '' };
          }
          if (command === 'open') {
            order.push('open');
            return { status: 0, stdout: '', stderr: '' };
          }
          throw new Error(`Unexpected command: ${command} ${args.join(' ')}`);
        },
        spawnRaw: () => ({ status: 0, stdout: Buffer.alloc(0), stderr: Buffer.alloc(0) }),
        log: () => {},
      });

      expect(order).toEqual(['ditto', 'lsregister -f', 'open']);
      expect(mtimeAtRegister).toBeGreaterThan(staleMs);
      expect(fs.statSync(installed).mtimeMs).toBeGreaterThan(staleMs);
    });
  });

  it('prepare-ocr-models pins SHA-256 digests and rejects tampered files', () => {
    for (const model of Object.values(MODELS)) {
      expect(model.sha256).toMatch(/^[0-9a-f]{64}$/);
      expect(model.urls.length).toBeGreaterThanOrEqual(2);
    }
    withTempDir((tmpDir) => {
      const sample = path.join(tmpDir, 'sample.bin');
      fs.writeFileSync(sample, Buffer.from('nami-ocr-checksum-test'));
      const digest = sha256File(sample);
      expect(() => verifyFileSha256(sample, digest, 'sample.bin')).not.toThrow();
      expect(() => verifyFileSha256(sample, '0'.repeat(64), 'sample.bin')).toThrow(/SHA-256 mismatch/);
    });
  });

  it('prepare-ocr-models converts eligible FP32 tensors to FP16 + Cast and skips small or non-finite tensors', () => {
    const varint = (n: number): Buffer => {
      const out: number[] = [];
      let v = n;
      while (v >= 0x80) {
        out.push((v & 0x7f) | 0x80);
        v >>>= 7;
      }
      out.push(v);
      return Buffer.from(out);
    };
    const lenField = (fieldNum: number, payload: Buffer): Buffer =>
      Buffer.concat([varint((fieldNum << 3) | 2), varint(payload.length), payload]);
    const intField = (fieldNum: number, value: number): Buffer =>
      Buffer.concat([varint((fieldNum << 3) | 0), varint(value)]);
    const makeFloatTensor = (name: string, values: number[]): Buffer => {
      const raw = Buffer.alloc(values.length * 4);
      values.forEach((v, i) => raw.writeFloatLE(v, i * 4));
      return Buffer.concat([
        intField(2, 1), // ONNX_FLOAT
        lenField(8, Buffer.from(name, 'utf8')),
        lenField(9, raw),
      ]);
    };

    const bigValid = makeFloatTensor('w_big', [1.5, -2.25, 0.5, 4.0]);
    const smallSkip = makeFloatTensor('w_small', [1.0, 2.0]);
    const nonFiniteSkip = makeFloatTensor('w_nan', [1.0, Number.NaN, 2.0, 3.0]);
    const overflowSkip = makeFloatTensor('w_huge', [1.0, 70000.0, 2.0, 3.0]);
    const graph = Buffer.concat([
      lenField(5, bigValid),
      lenField(5, smallSkip),
      lenField(5, nonFiniteSkip),
      lenField(5, overflowSkip),
    ]);
    const model = lenField(7, graph);

    withTempDir((tmpDir) => {
      const src = path.join(tmpDir, 'mini_fp32.onnx');
      const dst = path.join(tmpDir, 'mini_fp16.onnx');
      fs.writeFileSync(src, model);
      convertModelWeightsToFp16(src, dst, 4);

      const out = fs.readFileSync(dst);
      expect(out.length).toBeGreaterThan(0);
      expect(out.includes(Buffer.from('w_big__fp16', 'utf8'))).toBe(true);
      expect(out.includes(Buffer.from('Cast', 'utf8'))).toBe(true);
      expect(out.includes(Buffer.from('w_small__fp16', 'utf8'))).toBe(false);
      expect(out.includes(Buffer.from('w_nan__fp16', 'utf8'))).toBe(false);
      expect(out.includes(Buffer.from('w_huge__fp16', 'utf8'))).toBe(false);
      expect(fs.readdirSync(tmpDir).sort()).toEqual(['mini_fp16.onnx', 'mini_fp32.onnx']);
    });
  });
});
