/**
 * Download and prepare Nami's Windows PP-OCRv5 offline model bundle (<= 50 MB).
 *
 * Fetches official RapidOCR PP-OCRv5 ONNX weights from ModelScope:
 *   - PP-OCRv5_mobile_det.onnx (~4.60 MB)
 *   - PP-OCRv5_server_rec (FP32 ~80.66 MB -> weight-FP16 ~40.51 MB)
 *   - PP-OCRv5_server_rec_fp16.keys.txt (~0.07 MB)
 *
 * Total deployed model size: ~45.18 MB.
 * Large FLOAT32 initializers (>= 256 elements) are stored as FLOAT16 with a Cast(to=FLOAT)
 * node so ONNX Runtime constant-folds them once at session load and keeps full FP32 AVX2
 * CPU speed with >99.98% numerical parity.
 */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const DEFAULT_OUT_DIR = path.join(ROOT, 'src-tauri', 'resources', 'ocr-models');

const ONNX_FLOAT = 1;
const ONNX_FLOAT16 = 10;
const ONNX_ATTR_INT = 2;

const MODELS = {
  det: {
    name: 'PP-OCRv5_mobile_det.onnx',
    url: 'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.6.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_mobile_det.onnx',
  },
  recFp32: {
    name: 'ch_PP-OCRv5_rec_server_infer.onnx',
    url: 'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.6.0/onnx/PP-OCRv5/rec/ch_PP-OCRv5_rec_server_infer.onnx',
  },
  keys: {
    name: 'PP-OCRv5_server_rec_fp16.keys.txt',
    url: 'https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.6.0/paddle/PP-OCRv5/rec/ch_PP-OCRv5_rec_server_infer/ppocrv5_dict.txt',
  },
} as const;

const REC_FP16_NAME = 'PP-OCRv5_server_rec_fp16.onnx';
const MAX_MODEL_BUNDLE_BYTES = 50 * 1024 * 1024;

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

  fs.writeFileSync(dstPath, serializeFields(newModelFields));
}

async function downloadFile(url: string, dstPath: string): Promise<void> {
  const response = await fetch(url, { headers: { 'User-Agent': 'Mozilla/5.0' } });
  if (!response.ok) {
    throw new Error(`Failed to download ${url} (${response.status})`);
  }
  const bytes = Buffer.from(await response.arrayBuffer());
  fs.writeFileSync(dstPath, bytes);
}

async function main(): Promise<void> {
  const force = process.argv.includes('--force');
  const outDir = DEFAULT_OUT_DIR;
  fs.mkdirSync(outDir, { recursive: true });

  const detPath = path.join(outDir, MODELS.det.name);
  const keysPath = path.join(outDir, MODELS.keys.name);
  const recFp16Path = path.join(outDir, REC_FP16_NAME);

  if (force || !fs.existsSync(detPath) || fs.statSync(detPath).size === 0) {
    console.log(`Downloading ${MODELS.det.name}...`);
    await downloadFile(MODELS.det.url, detPath);
  }
  if (force || !fs.existsSync(keysPath) || fs.statSync(keysPath).size === 0) {
    console.log(`Downloading ${MODELS.keys.name}...`);
    await downloadFile(MODELS.keys.url, keysPath);
  }
  if (force || !fs.existsSync(recFp16Path) || fs.statSync(recFp16Path).size === 0) {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nami-ppocr-'));
    try {
      const fp32Path = path.join(tmpDir, MODELS.recFp32.name);
      console.log(`Downloading ${MODELS.recFp32.name}...`);
      await downloadFile(MODELS.recFp32.url, fp32Path);
      console.log(`Converting ${MODELS.recFp32.name} -> ${REC_FP16_NAME}...`);
      convertModelWeightsToFp16(fp32Path, recFp16Path);
    } finally {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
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
