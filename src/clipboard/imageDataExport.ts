import type { SmartImageData } from './smartDetail';

const MAX_SVG_RASTER_PX = 2048;
const BASE64_MARKER = ';base64,';
const SVG_UTF8_PREFIX = 'data:image/svg+xml;charset=utf-8,';
const UTF8_LENIENT_DECODER = new TextDecoder('utf-8', { fatal: false });

export function decodeUtf8Base64(base64: string): string | null {
  try {
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
    return UTF8_LENIENT_DECODER.decode(bytes);
  } catch {
    return null;
  }
}

export function extractBase64FromDataUri(src: string): string | null {
  const idx = src.indexOf(BASE64_MARKER);
  if (idx === -1) return null;
  const payload = src.slice(idx + BASE64_MARKER.length);
  return payload.length > 0 ? payload : null;
}

export function extractSvgMarkupFromImageData(imageData: SmartImageData, src: string): string | null {
  if (imageData.extension !== 'svg') return null;
  if (src.startsWith(SVG_UTF8_PREFIX)) {
    try {
      return decodeURIComponent(src.slice(SVG_UTF8_PREFIX.length));
    } catch {
      return null;
    }
  }
  const base64 = extractBase64FromDataUri(src);
  return base64 ? decodeUtf8Base64(base64) : null;
}

export function computeVectorRasterSize(
  naturalW: number,
  naturalH: number,
  minSidePt: number,
  dpr: number,
  maxPx = MAX_SVG_RASTER_PX,
): { width: number; height: number } {
  const w = Number.isFinite(naturalW) && naturalW > 0 ? naturalW : 300;
  const h = Number.isFinite(naturalH) && naturalH > 0 ? naturalH : 300;
  const minSide = Math.min(w, h);
  const upscale = minSide < minSidePt ? minSidePt / minSide : 1;
  const scaleDpr = Number.isFinite(dpr) && dpr > 0 ? dpr : 2;
  let targetW = w * upscale * scaleDpr;
  let targetH = h * upscale * scaleDpr;
  const maxDim = Math.max(targetW, targetH);
  if (maxDim > maxPx) {
    const clamp = maxPx / maxDim;
    targetW *= clamp;
    targetH *= clamp;
  }
  return {
    width: Math.max(1, Math.round(targetW)),
    height: Math.max(1, Math.round(targetH)),
  };
}

export function parseSvgIntrinsicDimensions(svg: string): { width: number; height: number } | null {
  const openMatch = /<svg\b[^>]*>/i.exec(svg);
  if (!openMatch) return null;
  const tag = openMatch[0];
  const wMatch = /\swidth\s*=\s*(?:"([0-9.]+)(?:px)?"|'([0-9.]+)(?:px)?')/i.exec(tag);
  const hMatch = /\sheight\s*=\s*(?:"([0-9.]+)(?:px)?"|'([0-9.]+)(?:px)?')/i.exec(tag);
  const w = Number(wMatch?.[1] ?? wMatch?.[2]);
  const h = Number(hMatch?.[1] ?? hMatch?.[2]);
  if (w > 0 && h > 0 && Number.isFinite(w) && Number.isFinite(h)) {
    return { width: w, height: h };
  }
  const vbMatch = /\sviewBox\s*=\s*(?:"([^"]*)"|'([^']*)')/i.exec(tag);
  if (vbMatch) {
    const parts = (vbMatch[1] ?? vbMatch[2] ?? '').trim().split(/[\s,]+/).map(Number);
    if (parts.length === 4 && parts[2] > 0 && parts[3] > 0 && Number.isFinite(parts[2]) && Number.isFinite(parts[3])) {
      return { width: parts[2], height: parts[3] };
    }
  }
  return null;
}

export function sizeSvgMarkup(
  svg: string,
  targetW: number,
  targetH: number,
  naturalW: number,
  naturalH: number,
): string {
  const openMatch = /<svg\b[^>]*>/i.exec(svg);
  if (!openMatch) return svg;
  let tag = openMatch[0];
  const closing = tag.endsWith('/>') ? '/>' : '>';
  let body = tag.slice(0, tag.length - closing.length);

  if (!/\sxmlns\s*=/i.test(body)) {
    body += ' xmlns="http://www.w3.org/2000/svg"';
  }
  if (!/\sviewBox\s*=/i.test(body) && naturalW > 0 && naturalH > 0) {
    body += ` viewBox="0 0 ${naturalW} ${naturalH}"`;
  }
  const widthRe = /(\s)width\s*=\s*(?:"[^"]*"|'[^']*')/i;
  if (widthRe.test(body)) {
    body = body.replace(widthRe, `$1width="${targetW}"`);
  } else {
    body += ` width="${targetW}"`;
  }
  const heightRe = /(\s)height\s*=\s*(?:"[^"]*"|'[^']*')/i;
  if (heightRe.test(body)) {
    body = body.replace(heightRe, `$1height="${targetH}"`);
  } else {
    body += ` height="${targetH}"`;
  }
  tag = `${body}${closing}`;
  return `${svg.slice(0, openMatch.index)}${tag}${svg.slice(openMatch.index + openMatch[0].length)}`;
}

function loadImageElement(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    const cleanup = () => {
      img.onload = null;
      img.onerror = null;
    };
    img.onload = () => {
      cleanup();
      resolve(img);
    };
    img.onerror = () => {
      cleanup();
      img.removeAttribute?.('src');
      reject(new Error('svg_load_failed'));
    };
    img.src = src;
  });
}

export interface PreparedSmartImage {
  imageBase64: string;
  naturalWidth?: number;
  naturalHeight?: number;
  vector: boolean;
}

function resolveVectorRasterSize(naturalW: number, naturalH: number): { width: number; height: number } {
  const dpr = Math.min(3, Math.max(2, window.devicePixelRatio || 2));
  return computeVectorRasterSize(naturalW, naturalH, 360, dpr, MAX_SVG_RASTER_PX);
}

export function rasterizeVectorImageForEnlarge(
  sourceImg: HTMLImageElement,
  naturalWidth?: number | null,
  naturalHeight?: number | null,
): PreparedSmartImage {
  const nw = naturalWidth && naturalWidth > 0
    ? naturalWidth
    : (sourceImg.naturalWidth > 0 ? sourceImg.naturalWidth : 300);
  const nh = naturalHeight && naturalHeight > 0
    ? naturalHeight
    : (sourceImg.naturalHeight > 0 ? sourceImg.naturalHeight : 300);
  const { width, height } = resolveVectorRasterSize(nw, nh);
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  try {
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('canvas_unavailable');
    ctx.clearRect(0, 0, width, height);
    ctx.drawImage(sourceImg, 0, 0, width, height);
    const pngUrl = canvas.toDataURL('image/png');
    const prefix = 'data:image/png;base64,';
    if (!pngUrl.startsWith(prefix) || pngUrl.length <= prefix.length) {
      throw new Error('canvas_encode_failed');
    }
    return {
      imageBase64: pngUrl.slice(prefix.length),
      naturalWidth: Math.max(1, Math.round(nw)),
      naturalHeight: Math.max(1, Math.round(nh)),
      vector: true,
    };
  } finally {
    canvas.width = 0;
    canvas.height = 0;
  }
}

export async function prepareSmartImageForEnlarge(
  imageData: SmartImageData,
  src: string,
  renderedImg: HTMLImageElement | null,
): Promise<PreparedSmartImage> {
  if (imageData.extension !== 'svg') {
    const rawBase64 = extractBase64FromDataUri(src);
    if (!rawBase64) throw new Error('image_payload_missing');
    return { imageBase64: rawBase64, vector: false };
  }

  const rawSvg = extractSvgMarkupFromImageData(imageData, src);
  const parsedDims = rawSvg ? parseSvgIntrinsicDimensions(rawSvg) : null;
  const nw = parsedDims?.width
    ?? (renderedImg && renderedImg.naturalWidth > 0 ? renderedImg.naturalWidth : 300);
  const nh = parsedDims?.height
    ?? (renderedImg && renderedImg.naturalHeight > 0 ? renderedImg.naturalHeight : 300);
  const { width, height } = resolveVectorRasterSize(nw, nh);

  let tempImg: HTMLImageElement | null = null;
  let sourceImg: HTMLImageElement | null = null;
  if (rawSvg) {
    const sized = sizeSvgMarkup(rawSvg, width, height, nw, nh);
    const dataUrl = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(sized)}`;
    try {
      tempImg = await loadImageElement(dataUrl);
      sourceImg = tempImg;
    } catch {
      sourceImg = renderedImg;
    }
  } else {
    sourceImg = renderedImg;
  }
  if (!sourceImg) throw new Error('svg_raster_failed');

  try {
    return rasterizeVectorImageForEnlarge(sourceImg, nw, nh);
  } finally {
    if (tempImg) {
      tempImg.onload = null;
      tempImg.onerror = null;
      tempImg.removeAttribute?.('src');
    }
  }
}
