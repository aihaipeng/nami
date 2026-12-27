/**
 * Download and prepare Nami's Windows PP-OCRv5 offline model bundle (<= 50 MB).
 *
 * Fetches official RapidOCR v3.6.0 PP-OCRv5 ONNX weights with mandatory SHA-256 verification:
 *   - PP-OCRv5_mobile_det.onnx (~4.60 MB)
 *   - PP-OCRv5_server_rec (FP32 ~80.66 MB -> weight-FP16 ~40.51 MB)
 *   - PP-OCRv5_server_rec_fp16.keys.txt (~0.07 MB)
 *
 * Total deployed model size: ~45.18 MB.
 * Large FLOAT32 initializers (>= 256 elements) are stored as FLOAT16 with a Cast(to=FLOAT)
 * node so ONNX Runtime constant-folds them once at session load and keeps full FP32 AVX2
 * CPU speed with >99.98% numerical parity.
 */

import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const DEFAULT_OUT_DIR = path.join(ROOT, 'src-tauri', 'resources', 'ocr-models');

const ONNX_FLOAT = 1;
const ONNX_FLOAT16 = 10;
const ONNX_ATTR_INT = 2;

export const MODELS = {
  det: {
    name: 'PP-OCRv5_mobile_det.onnx',
    sha256: '4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae',
    urls: [
      'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.6.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_mobile_det.onnx',
      'https://huggingface.co/RapidAI/RapidOCR/resolve/v3.6.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_mobile_det.onnx',
    ],
  },
  recFp32: {
    name: 'ch_PP-OCRv5_rec_server_infer.onnx',
    sha256: 'e09385400eaaaef34ceff54aeb7c4f0f1fe014c27fa8b9905d4709b65746562a',
    urls: [
      'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.6.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_server_infer.onnx',
      'https://huggingface.co/RapidAI/RapidOCR/resolve/v3.6.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_server_infer.onnx',
    ],
  },
  keys: {
    name: 'PP-OCRv5_server_rec_fp16.keys.txt',
    sha256: 'd1979e9f794c644c0d2e0b70a7fe14dd978e9dc644c0e71f14158cdf8342af1b',
    urls: [
      'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.6.0/paddle/PP-OCRv5/rec/ch_PP-OCRv5_rec_server_infer/ppocrv5_dict.txt',
      'https://huggingface.co/RapidAI/RapidOCR/resolve/v3.6.0/paddle/PP-OCRv5/rec/ch_PP-OCRv5_rec_server_infer/ppocrv5_dict.txt',
    ],
  },
} as const;

const REC_FP16_NAME = 'PP-OCRv5_server_rec_fp16.onnx';
const REC_FP16_HASH_SIDECAR = '.rec-fp16.sha256';
const MAX_MODEL_BUNDLE_BYTES = 50 * 1024 * 1024;
const DOWNLOAD_ATTEMPTS_PER_URL = 2;
const DOWNLOAD_TIMEOUT_MS = 180_000;

type ProtoField =
  | { fieldNum: number; wireType: 0; value: bigint }
  | { fieldNum: number; wireType: 1 | 2 | 5; value: Buffer };

function encodeVarint(raw: bigint | number): Buffer {
  let value = typeof raw === 'bigint' ? raw : BigInt(raw);
  if (value < 0n) {
    value = BigInt.asUintN(64, value);
  }
  const bytes: number[] = [];
  for (;;) {
    const b = Number(value & 0x7fn);
    value >>= 7n;
    if (value !== 0n) {
      bytes.push(b | 0x80);
    } else {
      bytes.push(b);
      return Buffer.from(bytes);
    }
  }
}

function decodeVarint(buf: Buffer, offset: number): [bigint, number] {
  let shift = 0n;
  let result = 0n;
  let pos = offset;
  for (;;) {
    const b = buf[pos++];
    result |= BigInt(b & 0x7f) << shift;
    if ((b & 0x80) === 0) {
      return [result, pos];
    }
    shift += 7n;
  }
}

function parseFields(buf: Buffer): ProtoField[] {
  const fields: ProtoField[] = [];
  let pos = 0;
  while (pos < buf.length) {
    const [tag, nextPos] = decodeVarint(buf, pos);
    pos = nextPos;
    const fieldNum = Number(tag >> 3n);
    const wireType = Number(tag & 0x7n);
    if (wireType === 0) {
      const [val, after] = decodeVarint(buf, pos);
      pos = after;
      fields.push({ fieldNum, wireType: 0, value: val });
    } else if (wireType === 1) {
      fields.push({ fieldNum, wireType: 1, value: buf.subarray(pos, pos + 8) });
      pos += 8;
    } else if (wireType === 2) {
      const [lenBig, afterLen] = decodeVarint(buf, pos);
      const len = Number(lenBig);
      pos = afterLen;
      fields.push({ fieldNum, wireType: 2, value: buf.subarray(pos, pos + len) });
      pos += len;
    } else if (wireType === 5) {
      fields.push({ fieldNum, wireType: 5, value: buf.subarray(pos, pos + 4) });
      pos += 4;
    } else {
      throw new Error(`Unsupported protobuf wire type ${wireType} for field ${fieldNum}`);
    }
  }
  return fields;
}

function serializeFields(fields: readonly ProtoField[]): Buffer {
  const chunks: Buffer[] = [];
  for (const field of fields) {
    chunks.push(encodeVarint((BigInt(field.fieldNum) << 3n) | BigInt(field.wireType)));
    if (field.wireType === 0) {
      chunks.push(encodeVarint(field.value));
    } else if (field.wireType === 1 || field.wireType === 5) {
      chunks.push(field.value);
    } else {
      chunks.push(encodeVarint(field.value.length));
      chunks.push(field.value);
    }
  }
  return Buffer.concat(chunks);
}

function makeCastNode(srcName: string, dstName: string, idx: number): Buffer {
  const attr = serializeFields([
    { fieldNum: 1, wireType: 2, value: Buffer.from('to', 'utf8') },
    { fieldNum: 3, wireType: 0, value: BigInt(ONNX_FLOAT) },
    { fieldNum: 20, wireType: 0, value: BigInt(ONNX_ATTR_INT) },
  ]);
  return serializeFields([
    { fieldNum: 1, wireType: 2, value: Buffer.from(srcName, 'utf8') },
    { fieldNum: 2, wireType: 2, value: Buffer.from(dstName, 'utf8') },
    { fieldNum: 3, wireType: 2, value: Buffer.from(`__nami_fp16_cast_${idx}`, 'utf8') },
    { fieldNum: 4, wireType: 2, value: Buffer.from('Cast', 'utf8') },
    { fieldNum: 5, wireType: 2, value: attr },
  ]);
}

function float32ToFloat16Bits(value: number): number {
  const f32 = new Float32Array(1);
  const u32 = new Uint32Array(f32.buffer);
  f32[0] = value;
  const bits = u32[0];
  const sign = (bits >>> 16) & 0x8000;
  let exp = ((bits >>> 23) & 0xff) - 127 + 15;
  let mant = bits & 0x007fffff;

  if (exp <= 0) {
    if (exp < -10) return sign;
    mant = (mant | 0x00800000) >>> (1 - exp);
    return sign | ((mant + 0x00001000) >>> 13);
  }
  if (exp === 0xff - 127 + 15) {
    return mant === 0 ? sign | 0x7c00 : sign | 0x7e00;
  }
  if (exp > 30) {
    return sign | 0x7c00;
  }
  const rounded = mant + 0x00001000;
  if (rounded & 0x00800000) {
    exp += 1;
    if (exp > 30) return sign | 0x7c00;
    return sign | (exp << 10);
  }
  return sign | (exp << 10) | (rounded >>> 13);
}

function convertTensorToFp16(
  rawTensor: Buffer,
  minElems = 256,
): { tensor: Buffer; fp16Name: string; origName: string } | null {
  const fields = parseFields(rawTensor);
  let dataType: number | null = null;
  let name: string | null = null;
  let rawData: Buffer | null = null;
  const floatChunks: Buffer[] = [];

  for (const field of fields) {
    if (field.fieldNum === 2 && field.wireType === 0) {
      dataType = Number(field.value);
    } else if (field.fieldNum === 8 && field.wireType === 2) {
      name = field.value.toString('utf8');
    } else if (field.fieldNum === 9 && field.wireType === 2) {
      rawData = field.value;
    } else if (field.fieldNum === 4 && (field.wireType === 2 || field.wireType === 5)) {
      floatChunks.push(field.value);
    }
  }

  if (dataType !== ONNX_FLOAT || !name) return null;
  const f32Bytes = rawData ?? (floatChunks.length > 0 ? Buffer.concat(floatChunks) : null);
  if (!f32Bytes || f32Bytes.length % 4 !== 0) return null;

  const count = f32Bytes.length / 4;
  if (count < minElems) return null;

  const fp16Out = Buffer.allocUnsafe(count * 2);
  for (let i = 0; i < count; i++) {
    const v = f32Bytes.readFloatLE(i * 4);
    if (!Number.isFinite(v) || Math.abs(v) > 60000) {
      return null;
    }
    fp16Out.writeUInt16LE(float32ToFloat16Bits(v), i * 2);
  }

  const fp16Name = `${name}__fp16`;
  const newFields: ProtoField[] = [];
  for (const field of fields) {
    if (field.fieldNum === 2) {
      newFields.push({ fieldNum: 2, wireType: 0, value: BigInt(ONNX_FLOAT16) });
    } else if (field.fieldNum === 8) {
      newFields.push({ fieldNum: 8, wireType: 2, value: Buffer.from(fp16Name, 'utf8') });
    } else if (field.fieldNum === 4 || field.fieldNum === 9) {
      continue;
    } else {
      newFields.push(field);
    }
  }
  newFields.push({ fieldNum: 9, wireType: 2, value: fp16Out });
  return { tensor: serializeFields(newFields), fp16Name, origName: name };
}

export function convertModelWeightsToFp16(srcPath: string, dstPath: string, minElems = 256): void {
  const modelFields = parseFields(fs.readFileSync(srcPath));
  let converted = 0;
  const newModelFields: ProtoField[] = [];

  for (const field of modelFields) {
    if (field.fieldNum === 7 && field.wireType === 2) {
      const graphFields = parseFields(field.value);
      const castNodes: ProtoField[] = [];
      const existingNodes: ProtoField[] = [];
      const otherFields: ProtoField[] = [];

      for (const gf of graphFields) {
        if (gf.fieldNum === 1 && gf.wireType === 2) {
          existingNodes.push(gf);
        } else if (gf.fieldNum === 5 && gf.wireType === 2) {
          const res = convertTensorToFp16(gf.value, minElems);
          if (res) {
            otherFields.push({ fieldNum: 5, wireType: 2, value: res.tensor });
            castNodes.push({
              fieldNum: 1,
              wireType: 2,
              value: makeCastNode(res.fp16Name, res.origName, converted),
            });
            converted += 1;
          } else {
            otherFields.push(gf);
          }
        } else {
          otherFields.push(gf);
        }
      }
      newModelFields.push({
        fieldNum: 7,
        wireType: 2,
        value: serializeFields([...castNodes, ...existingNodes, ...otherFields]),
      });
    } else {
      newModelFields.push(field);
    }
  }

  const tmpPath = `${dstPath}.fp16-${process.pid}-${Date.now()}`;
  try {
    fs.writeFileSync(tmpPath, serializeFields(newModelFields));
    fs.renameSync(tmpPath, dstPath);
  } catch (err) {
    fs.rmSync(tmpPath, { force: true });
    throw err;
  }
}

export function sha256File(filePath: string): string {
  return createHash('sha256').update(fs.readFileSync(filePath)).digest('hex');
}

export function verifyFileSha256(filePath: string, expectedSha256: string, label: string): void {
  const actual = sha256File(filePath);
  if (actual !== expectedSha256.toLowerCase()) {
    throw new Error(
      `SHA-256 mismatch for ${label}: expected ${expectedSha256.toLowerCase()}, got ${actual}`,
    );
  }
}

function orderedUrls(urls: readonly string[], preferGlobalMirror: boolean): string[] {
  if (!preferGlobalMirror) return [...urls];
  return [...urls].sort((a, b) => {
    const aHf = a.includes('huggingface.co') ? 0 : 1;
    const bHf = b.includes('huggingface.co') ? 0 : 1;
    return aHf - bHf;
  });
}

async function downloadVerified(
  urls: readonly string[],
  expectedSha256: string,
  dstPath: string,
  label: string,
  preferGlobalMirror = false,
): Promise<void> {
  const errors: string[] = [];
  for (const url of orderedUrls(urls, preferGlobalMirror)) {
    for (let attempt = 1; attempt <= DOWNLOAD_ATTEMPTS_PER_URL; attempt++) {
      const tmpPath = `${dstPath}.download-${process.pid}-${Date.now()}`;
      try {
        const response = await fetch(url, {
          headers: { 'User-Agent': 'Nami/1.0' },
          signal: AbortSignal.timeout(DOWNLOAD_TIMEOUT_MS),
        });
        if (!response.ok) {
          throw new Error(`HTTP ${response.status}`);
        }
        const bytes = Buffer.from(await response.arrayBuffer());
        fs.writeFileSync(tmpPath, bytes);
        verifyFileSha256(tmpPath, expectedSha256, label);
        fs.renameSync(tmpPath, dstPath);
        return;
      } catch (err) {
        fs.rmSync(tmpPath, { force: true });
        const detail = err instanceof Error ? err.message : String(err);
        errors.push(`${url} (attempt ${attempt}): ${detail}`);
        if (attempt < DOWNLOAD_ATTEMPTS_PER_URL) {
          await new Promise((resolve) => setTimeout(resolve, 1000 * attempt));
        }
      }
    }
  }
  throw new Error(`Failed to download verified ${label}:\n  ${errors.join('\n  ')}`);
}

function hasValidVerifiedFile(filePath: string, expectedSha256: string): boolean {
  return fs.existsSync(filePath) && fs.statSync(filePath).size > 0 && sha256File(filePath) === expectedSha256;
}

function hasValidRecFp16Cache(recFp16Path: string, sidecarPath: string): boolean {
  if (!fs.existsSync(recFp16Path) || !fs.existsSync(sidecarPath)) return false;
  if (fs.statSync(recFp16Path).size === 0) return false;
  const expected = fs.readFileSync(sidecarPath, 'utf8').trim();
  const prefix = `${MODELS.recFp32.sha256}:`;
  if (!expected.startsWith(prefix)) return false;
  return sha256File(recFp16Path) === expected.slice(prefix.length);
}

async function main(): Promise<void> {
  const force = process.argv.includes('--force');
  const release = process.argv.includes('--release');
  const preferGlobalMirror = release || process.env.CI === 'true';
  const outDir = DEFAULT_OUT_DIR;
  fs.mkdirSync(outDir, { recursive: true });

  const detPath = path.join(outDir, MODELS.det.name);
  const keysPath = path.join(outDir, MODELS.keys.name);
  const recFp16Path = path.join(outDir, REC_FP16_NAME);
  const recFp16Sidecar = path.join(outDir, REC_FP16_HASH_SIDECAR);

  if (force || !hasValidVerifiedFile(detPath, MODELS.det.sha256)) {
    console.log(`Downloading and verifying ${MODELS.det.name}...`);
    await downloadVerified(MODELS.det.urls, MODELS.det.sha256, detPath, MODELS.det.name, preferGlobalMirror);
  } else {
    verifyFileSha256(detPath, MODELS.det.sha256, MODELS.det.name);
  }

  if (force || !hasValidVerifiedFile(keysPath, MODELS.keys.sha256)) {
    console.log(`Downloading and verifying ${MODELS.keys.name}...`);
    await downloadVerified(MODELS.keys.urls, MODELS.keys.sha256, keysPath, MODELS.keys.name, preferGlobalMirror);
  } else {
    verifyFileSha256(keysPath, MODELS.keys.sha256, MODELS.keys.name);
  }

  if (force || release || !hasValidRecFp16Cache(recFp16Path, recFp16Sidecar)) {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-ppocr-'));
    try {
      const fp32Path = path.join(tmpDir, MODELS.recFp32.name);
      console.log(`Downloading and verifying ${MODELS.recFp32.name}...`);
      await downloadVerified(
        MODELS.recFp32.urls,
        MODELS.recFp32.sha256,
        fp32Path,
        MODELS.recFp32.name,
        preferGlobalMirror,
      );
      console.log(`Converting ${MODELS.recFp32.name} -> ${REC_FP16_NAME}...`);
      convertModelWeightsToFp16(fp32Path, recFp16Path);
      if (!release) {
        fs.writeFileSync(recFp16Sidecar, `${MODELS.recFp32.sha256}:${sha256File(recFp16Path)}\n`, 'utf8');
      }
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  }

  if (release) {
    // Strip tracked placeholders and local cache sidecars before NSIS resource glob packaging
    // so non-model files are never shipped inside the end-user installer.
    fs.rmSync(path.join(outDir, '.gitkeep'), { force: true });
    fs.rmSync(recFp16Sidecar, { force: true });
  }

  let totalBytes = 0;
  for (const filePath of [detPath, recFp16Path, keysPath]) {
    const size = fs.statSync(filePath).size;
    totalBytes += size;
    console.log(`  ${path.basename(filePath)}: ${(size / 1024 / 1024).toFixed(2)} MB`);
  }
  console.log(`Total PP-OCRv5 model bundle: ${(totalBytes / 1024 / 1024).toFixed(2)} MB`);
  if (totalBytes > MAX_MODEL_BUNDLE_BYTES) {
    throw new Error(`Model bundle exceeded 50 MB limit (${(totalBytes / 1024 / 1024).toFixed(2)} MB)`);
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error: unknown) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  });
}
