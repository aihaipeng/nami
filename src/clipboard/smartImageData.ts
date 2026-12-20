import { svgOpenTagEnd } from './smartXml';
import { trimClassifyNoiseBounds } from './textClassify';

const MAX_IMAGE_DATA_CHARS = 200_000;

export type SmartImageExtension = 'svg' | 'png' | 'jpg' | 'gif' | 'webp' | 'avif' | 'bmp' | 'ico';

export interface SmartImageData {
  kind: 'imageData';
  sourceKind: 'svg' | 'data-uri';
  format: string;
  extension: SmartImageExtension;
}

function stripLeadingSvgProlog(raw: string): string {
  let rest = raw.trimStart();
  while (true) {
    if (rest.startsWith('<?xml')) {
      const end = rest.indexOf('?>');
      if (end === -1) return '';
      rest = rest.slice(end + 2).trimStart();
    } else if (/^<!DOCTYPE\s+svg\b/i.test(rest)) {
      const end = rest.indexOf('>');
      if (end === -1) return '';
      rest = rest.slice(end + 1).trimStart();
    } else if (rest.startsWith('<!--')) {
      const end = rest.indexOf('-->');
      if (end === -1) return '';
      rest = rest.slice(end + 3).trimStart();
    } else {
      break;
    }
  }
  return rest;
}

function stripTrailingHtmlComments(raw: string): string {
  let rest = raw.trimEnd();
  while (rest.endsWith('-->')) {
    const start = rest.lastIndexOf('<!--');
    if (start === -1) break;
    rest = rest.slice(0, start).trimEnd();
  }
  return rest;
}

const IMAGE_DATA_URI_HEADER_RE = /^data:image\/(png|jpe?g|gif|webp|svg\+xml|avif|bmp|x-icon|vnd\.microsoft\.icon|ico)((?:;[a-z0-9.+-]+=[a-z0-9.+-]+)*)(;base64)?$/i;

const IMAGE_FORMATS: Record<string, { label: string; extension: SmartImageExtension }> = {
  png: { label: 'PNG', extension: 'png' },
  jpg: { label: 'JPEG', extension: 'jpg' },
  jpeg: { label: 'JPEG', extension: 'jpg' },
  gif: { label: 'GIF', extension: 'gif' },
  webp: { label: 'WebP', extension: 'webp' },
  'svg+xml': { label: 'SVG', extension: 'svg' },
  avif: { label: 'AVIF', extension: 'avif' },
  bmp: { label: 'BMP', extension: 'bmp' },
  'x-icon': { label: 'ICO', extension: 'ico' },
  'vnd.microsoft.icon': { label: 'ICO', extension: 'ico' },
  ico: { label: 'ICO', extension: 'ico' },
};

// Check a bounded prefix; only the on-demand preview should decode the whole image.
function matchesImageHeader(clean: string, extension: SmartImageExtension): boolean {
  const head = atob(clean.slice(0, extension === 'svg' ? 2048 : 64));
  switch (extension) {
    case 'png': return head.startsWith('\x89PNG\r\n\x1a\n');
    case 'jpg': return head.startsWith('\xff\xd8\xff');
    case 'gif': return head.startsWith('GIF87a') || head.startsWith('GIF89a');
    case 'webp': return head.startsWith('RIFF') && head.slice(8, 12) === 'WEBP';
    case 'bmp': return head.startsWith('BM');
    case 'ico': return head.startsWith('\0\0\x01\0');
    case 'avif': return head.slice(4, 8) === 'ftyp' && /avi[fs]/.test(head.slice(8));
    case 'svg': return hasSvgPrefix(head.replace(/^\xef\xbb\xbf/, ''));
  }
}

function validateStandardBase64(input: string, extension: SmartImageExtension): { clean: string; hasWhitespace: boolean } | null {
  const hasWhitespace = /\s/.test(input);
  const clean = hasWhitespace ? input.replace(/\s+/g, '') : input;
  if (clean.length < 8 || clean.length % 4 === 1 || (clean.endsWith('=') && clean.length % 4 !== 0)
    || !/^[A-Za-z0-9+/]+={0,2}$/.test(clean) || !matchesImageHeader(clean, extension)) return null;
  return { clean, hasWhitespace };
}

const SVG_PREFIX = /^<svg(?=[\s/>])/i;

export function hasSvgPrefix(sample: string): boolean {
  return SVG_PREFIX.test(stripLeadingSvgProlog(sample));
}

function parseInlineSvgEnvelope(raw: string): { svg: string; openEnd: number } | null {
  const head = stripLeadingSvgProlog(raw);
  if (!SVG_PREFIX.test(head)) return null;
  const svg = stripTrailingHtmlComments(head);
  const openEnd = svgOpenTagEnd(svg);
  return openEnd === -1 ? null : { svg, openEnd };
}

function normalizeSvgMarkup(svg: string, openEnd: number): string {
  const openTag = svg.slice(0, openEnd + 1);
  return /\bxmlns\s*=/i.test(openTag)
    ? svg
    : `${svg.slice(0, 4)} xmlns="http://www.w3.org/2000/svg"${svg.slice(4)}`;
}

type ParsedImageData =
  | {
    kind: 'base64';
    header: string;
    subtype: string;
    params: string;
    format: string;
    extension: SmartImageExtension;
    clean: string;
    hasWhitespace: boolean;
  }
  | { kind: 'data-svg'; svg: string; openEnd: number }
  | { kind: 'inline-svg'; svg: string; openEnd: number };

export function hasImageDataUriPrefix(sample: string): boolean {
  const comma = sample.indexOf(',');
  return comma >= 11 && comma <= 160 && comma + 1 < sample.length && IMAGE_DATA_URI_HEADER_RE.test(sample.slice(0, comma));
}

function parseImageDataDescriptor(trimmed: string): ParsedImageData | null {
  if (trimmed.length < 6) return null;
  const c0 = trimmed.charCodeAt(0);
  if (c0 !== 60 && c0 !== 100 && c0 !== 68) return null; // '<', 'd', 'D'

  if (c0 === 100 || c0 === 68) {
    const commaIdx = trimmed.indexOf(',');
    if (commaIdx < 11 || commaIdx > 160 || commaIdx + 1 >= trimmed.length) return null;
    const header = trimmed.slice(0, commaIdx);
    const match = IMAGE_DATA_URI_HEADER_RE.exec(header);
    if (!match) return null;
    const subtype = match[1].toLowerCase();
    const spec = IMAGE_FORMATS[subtype];
    if (!spec) return null;
    const payload = trimmed.slice(commaIdx + 1);

    if (match[3]) {
      const validated = validateStandardBase64(payload, spec.extension);
      if (!validated) return null;
      if (subtype === 'svg+xml') {
        let decodedSvg = '';
        try {
          decodedSvg = atob(validated.clean);
        } catch {
          return null;
        }
        if (!parseInlineSvgEnvelope(decodedSvg)) return null;
      }
      return {
        kind: 'base64',
        header,
        subtype,
        params: match[2] ?? '',
        format: spec.label,
        extension: spec.extension,
        clean: validated.clean,
        hasWhitespace: validated.hasWhitespace,
      };
    }

    if (subtype !== 'svg+xml') return null;
    let decoded = payload;
    try {
      decoded = decodeURIComponent(payload);
    } catch {
      // Allow unencoded inline SVG inside data:image/svg+xml,...
    }
    const envelope = parseInlineSvgEnvelope(decoded);
    return envelope ? { kind: 'data-svg', ...envelope } : null;
  }

  const envelope = parseInlineSvgEnvelope(trimmed);
  return envelope ? { kind: 'inline-svg', ...envelope } : null;
}

export function parseSmartImageData(trimmed: string): SmartImageData | null {
  if (trimmed.length > MAX_IMAGE_DATA_CHARS) return null;
  const parsed = parseImageDataDescriptor(trimmed);
  if (!parsed) return null;

  if (parsed.kind === 'base64') {
    return {
      kind: 'imageData',
      sourceKind: 'data-uri',
      format: parsed.format,
      extension: parsed.extension,
    };
  }

  return {
    kind: 'imageData',
    sourceKind: parsed.kind === 'data-svg' ? 'data-uri' : 'svg',
    format: 'SVG',
    extension: 'svg',
  };
}

/**
 * Lazily builds the canonical `data:image/*` URI only when the user opens the
 * on-demand preview, avoiding eager SVG `encodeURIComponent` and duplicate string
 * retention during normal plain-text browsing.
 */
export function buildSmartImageDataSrc(raw: string): string | null {
  if (!raw || raw.length > MAX_IMAGE_DATA_CHARS) return null;
  const { trimmed } = trimClassifyNoiseBounds(raw);
  const parsed = parseImageDataDescriptor(trimmed);
  if (!parsed) return null;

  if (parsed.kind === 'base64') {
    const canonicalHeader = `data:image/${parsed.subtype}${parsed.params};base64`;
    return !parsed.hasWhitespace && parsed.header === canonicalHeader
      ? trimmed
      : `${canonicalHeader},${parsed.clean}`;
  }

  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(normalizeSvgMarkup(parsed.svg, parsed.openEnd))}`;
}
