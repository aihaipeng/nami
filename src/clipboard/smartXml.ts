import { trimClassifyNoiseBounds } from './textClassify';

export interface SmartXml {
  kind: 'xml';
}

export const MAX_SMART_XML_CHARS = 200_000;
const MAX_SMART_XML_DEPTH = 64;
const MAX_SMART_XML_NODES = 10_000;

const XML_NAME_RE = /^[A-Za-z_:][A-Za-z0-9._:-]*$/;
const DOCTYPE_HTML_RE = /^<!DOCTYPE\s+html(?:\s|>|$)/i;

type XmlMiscNode =
  | { kind: 'pi'; raw: string; isXmlDecl: boolean }
  | { kind: 'comment'; raw: string }
  | { kind: 'doctype'; raw: string };

type XmlChildNode =
  | XmlElementNode
  | { kind: 'text'; text: string }
  | { kind: 'cdata'; raw: string }
  | { kind: 'comment'; raw: string }
  | { kind: 'pi'; raw: string };

interface XmlElementNode {
  kind: 'element';
  name: string;
  openTagRaw: string;
  selfClosing: boolean;
  children: XmlChildNode[];
}

interface ParsedXmlDocument {
  prolog: XmlMiscNode[];
  root: XmlElementNode;
  epilog: XmlMiscNode[];
  hasXmlDecl: boolean;
  elementCount: number;
}

function isXmlWhitespace(code: number): boolean {
  return code === 32 || code === 9 || code === 10 || code === 13;
}

function isXmlNameChar(code: number): boolean {
  return (
    (code >= 65 && code <= 90)
    || (code >= 97 && code <= 122)
    || (code >= 48 && code <= 57)
    || code === 95 // '_'
    || code === 45 // '-'
    || code === 46 // '.'
    || code === 58 // ':'
  );
}

function skipWs(text: string, index: number): number {
  let i = index;
  while (i < text.length && isXmlWhitespace(text.charCodeAt(i))) i += 1;
  return i;
}

function validateXmlAttributes(attrSlice: string): boolean {
  let i = 0;
  const len = attrSlice.length;
  while (i < len) {
    i = skipWs(attrSlice, i);
    if (i >= len) return true;
    const nameStart = i;
    while (i < len && isXmlNameChar(attrSlice.charCodeAt(i))) i += 1;
    const name = attrSlice.slice(nameStart, i);
    if (!name || !XML_NAME_RE.test(name)) return false;
    i = skipWs(attrSlice, i);
    if (i >= len || attrSlice.charCodeAt(i) !== 61) return false; // '='
    i = skipWs(attrSlice, i + 1);
    if (i >= len) return false;
    const quote = attrSlice.charCodeAt(i);
    if (quote !== 34 && quote !== 39) return false; // '"' or '\''
    i += 1;
    let closed = false;
    while (i < len) {
      const ch = attrSlice.charCodeAt(i);
      if (ch === quote) {
        closed = true;
        i += 1;
        break;
      }
      if (ch === 60) return false; // raw '<' prohibited inside XML attribute values
      i += 1;
    }
    if (!closed) return false;
    if (i < len && !isXmlWhitespace(attrSlice.charCodeAt(i))) return false;
  }
  return true;
}

function scanStartTagEnd(text: string, startLt: number): number {
  let i = startLt + 1;
  const len = text.length;
  let quote = 0;
  while (i < len) {
    const ch = text.charCodeAt(i);
    if (quote !== 0) {
      if (ch === quote) quote = 0;
      else if (ch === 60) return -1;
    } else if (ch === 34 || ch === 39) {
      quote = ch;
    } else if (ch === 60) {
      return -1;
    } else if (ch === 62) {
      return i;
    }
    i += 1;
  }
  return -1;
}

function scanDoctypeEnd(text: string, startLt: number): number {
  let i = startLt + 9; // after '<!DOCTYPE'
  const len = text.length;
  let quote = 0;
  let bracketDepth = 0;
  while (i < len) {
    const ch = text.charCodeAt(i);
    if (quote !== 0) {
      if (ch === quote) quote = 0;
    } else if (ch === 34 || ch === 39) {
      quote = ch;
    } else if (ch === 91) { // '['
      bracketDepth += 1;
    } else if (ch === 93) { // ']'
      if (bracketDepth === 0) return -1;
      bracketDepth -= 1;
    } else if (ch === 62 && bracketDepth === 0) {
      return i;
    }
    i += 1;
  }
  return -1;
}

function parseXmlDocument(trimmed: string, svgOnly = false): ParsedXmlDocument | null {
  const len = trimmed.length;
  if (len < 6 || len > MAX_SMART_XML_CHARS) return null;
  if (trimmed.charCodeAt(0) !== 60 || trimmed.charCodeAt(len - 1) !== 62) return null;

  const prolog: XmlMiscNode[] = [];
  const epilog: XmlMiscNode[] = [];
  const stack: XmlElementNode[] = [];
  let root: XmlElementNode | null = null;
  let hasXmlDecl = false;
  let hasHtmlDoctype = false;
  let elementCount = 0;
  let nodeCount = 0;
  let svgUseCount = 0;
  let pos = 0;

  const countNode = () => {
    nodeCount += 1;
    return nodeCount <= MAX_SMART_XML_NODES;
  };

  while (pos < len) {
    if (trimmed.charCodeAt(pos) !== 60) {
      const nextLt = trimmed.indexOf('<', pos);
      const end = nextLt === -1 ? len : nextLt;
      const chunk = trimmed.slice(pos, end);
      if (stack.length === 0) {
        if (chunk.trim().length > 0) return null;
      } else {
        if (!countNode()) return null;
        if (!svgOnly) stack[stack.length - 1].children.push({ kind: 'text', text: chunk });
      }
      pos = end;
      continue;
    }

    // Comments: <!-- ... -->
    if (trimmed.startsWith('<!--', pos)) {
      const end = trimmed.indexOf('-->', pos + 4);
      if (end === -1) return null;
      const body = trimmed.slice(pos + 4, end);
      if (body.includes('--') || body.endsWith('-')) return null;
      const raw = trimmed.slice(pos, end + 3);
      if (!countNode()) return null;
      if (stack.length > 0) {
        if (!svgOnly) stack[stack.length - 1].children.push({ kind: 'comment', raw });
      } else if (!root) {
        prolog.push({ kind: 'comment', raw });
      } else {
        epilog.push({ kind: 'comment', raw });
      }
      pos = end + 3;
      continue;
    }

    // Processing instruction: <?target ... ?>
    if (trimmed.startsWith('<?', pos)) {
      const end = trimmed.indexOf('?>', pos + 2);
      if (end === -1) return null;
      const inner = trimmed.slice(pos + 2, end);
      let nameEnd = 0;
      while (nameEnd < inner.length && !isXmlWhitespace(inner.charCodeAt(nameEnd))) nameEnd += 1;
      const target = inner.slice(0, nameEnd);
      if (!XML_NAME_RE.test(target)) return null;
      const isXmlDecl = target.toLowerCase() === 'xml';
      if (isXmlDecl) {
        if (target !== 'xml' || pos !== 0 || root !== null || prolog.length > 0) return null;
        hasXmlDecl = true;
      }
      const raw = trimmed.slice(pos, end + 2);
      if (!countNode()) return null;
      if (stack.length > 0) {
        if (!svgOnly) stack[stack.length - 1].children.push({ kind: 'pi', raw });
      } else if (!root) {
        prolog.push({ kind: 'pi', raw, isXmlDecl });
      } else {
        epilog.push({ kind: 'pi', raw, isXmlDecl: false });
      }
      pos = end + 2;
      continue;
    }

    // CDATA: <![CDATA[ ... ]]>
    if (trimmed.startsWith('<![CDATA[', pos)) {
      if (stack.length === 0) return null;
      const end = trimmed.indexOf(']]>', pos + 9);
      if (end === -1) return null;
      if (!countNode()) return null;
      if (!svgOnly) stack[stack.length - 1].children.push({ kind: 'cdata', raw: trimmed.slice(pos, end + 3) });
      pos = end + 3;
      continue;
    }

    // DOCTYPE: <!DOCTYPE ...>
    if (trimmed.startsWith('<!DOCTYPE', pos) && (pos + 9 >= len || isXmlWhitespace(trimmed.charCodeAt(pos + 9)))) {
      if (root !== null || stack.length > 0) return null;
      const end = scanDoctypeEnd(trimmed, pos);
      if (end === -1) return null;
      const raw = trimmed.slice(pos, end + 1);
      if (DOCTYPE_HTML_RE.test(raw)) hasHtmlDoctype = true;
      if (!countNode()) return null;
      prolog.push({ kind: 'doctype', raw });
      pos = end + 1;
      continue;
    }

    // Any other `<!...` outside comment/CDATA/DOCTYPE is invalid XML.
    if (trimmed.startsWith('<!', pos)) return null;

    // Closing tag: </name>
    if (trimmed.startsWith('</', pos)) {
      if (stack.length === 0) return null;
      const gt = trimmed.indexOf('>', pos + 2);
      if (gt === -1) return null;
      const closeName = trimmed.slice(pos + 2, gt).trim();
      const top = stack[stack.length - 1];
      if (!closeName || closeName !== top.name) return null;
      if (trimmed.slice(pos + 2, pos + 2 + closeName.length) !== closeName) return null;
      stack.pop();
      pos = gt + 1;
      continue;
    }

    // Opening or self-closing tag: <name ...> or <name .../>
    if (root !== null && stack.length === 0) return null;
    const gt = scanStartTagEnd(trimmed, pos);
    if (gt === -1) return null;
    const inside = trimmed.slice(pos + 1, gt);
    const selfClosing = inside.endsWith('/');
    const tagBody = selfClosing ? inside.slice(0, -1) : inside;
    let nameEnd = 0;
    while (nameEnd < tagBody.length && isXmlNameChar(tagBody.charCodeAt(nameEnd))) nameEnd += 1;
    const name = tagBody.slice(0, nameEnd);
    if (!name || !XML_NAME_RE.test(name)) return null;
    const rest = tagBody.slice(nameEnd);
    if (rest.length > 0 && !isXmlWhitespace(rest.charCodeAt(0))) return null;
    if (!validateXmlAttributes(rest)) return null;

    elementCount += 1;
    if (!countNode()) return null;
    if (svgOnly) {
      const lowerName = name.toLowerCase();
      if (lowerName === 'script' || lowerName === 'foreignobject') return null;
      if (lowerName === 'use') {
        svgUseCount += 1;
        if (svgUseCount > 64) return null;
      }
    }

    // A preview only needs balanced tags, not an AST retaining every SVG path.
    if (svgOnly && selfClosing && stack.length > 0) {
      pos = gt + 1;
      continue;
    }
    const element: XmlElementNode = {
      kind: 'element',
      name,
      openTagRaw: trimmed.slice(pos, gt + 1),
      selfClosing,
      children: [],
    };
    if (stack.length === 0) {
      root = element;
      if ((root.name.toLowerCase() === 'svg') !== svgOnly) return null;
    } else if (!svgOnly) {
      stack[stack.length - 1].children.push(element);
    }
    if (!selfClosing) {
      if (stack.length + 1 > MAX_SMART_XML_DEPTH) return null;
      stack.push(element);
    }
    pos = gt + 1;
  }

  if (stack.length !== 0 || !root) return null;
  if (!svgOnly && !hasXmlDecl && (hasHtmlDoctype || root.name.toLowerCase() === 'html' || elementCount < 2)) return null;

  return { prolog, root, epilog, hasXmlDecl, elementCount };
}

export function svgOpenTagEnd(svg: string): number {
  const doc = parseXmlDocument(svg, true);
  return doc ? doc.root.openTagRaw.length - 1 : -1;
}

function hasInlineMixedContent(children: XmlChildNode[]): boolean {
  let hasElementLike = false;
  let hasSignificantText = false;
  for (const child of children) {
    if (child.kind === 'text') {
      if (child.text.trim().length > 0) hasSignificantText = true;
    } else {
      hasElementLike = true;
    }
    if (hasElementLike && hasSignificantText) return true;
  }
  return false;
}

function formatXmlElementMinified(el: XmlElementNode): string {
  if (el.selfClosing) return el.openTagRaw;
  if (el.children.length === 0) return `${el.openTagRaw}</${el.name}>`;
  if (hasInlineMixedContent(el.children)) {
    const inner = el.children.map((child) => (
      child.kind === 'element'
        ? formatXmlElementMinified(child)
        : child.kind === 'text'
          ? child.text
          : child.raw
    )).join('');
    return `${el.openTagRaw}${inner}</${el.name}>`;
  }

  let hasNonText = false;
  let textOnly = '';
  for (const child of el.children) {
    if (child.kind !== 'text') {
      hasNonText = true;
      break;
    }
    textOnly += child.text;
  }
  if (!hasNonText) {
    const cleanText = textOnly.trim();
    return `${el.openTagRaw}${cleanText}</${el.name}>`;
  }

  const inner = el.children
    .filter((child) => child.kind !== 'text')
    .map((child) => (child.kind === 'element' ? formatXmlElementMinified(child) : child.raw))
    .join('');
  return `${el.openTagRaw}${inner}</${el.name}>`;
}

function formatXmlElementPretty(el: XmlElementNode, depth: number): string {
  const indent = '  '.repeat(depth);
  if (el.selfClosing) return `${indent}${el.openTagRaw}`;
  if (el.children.length === 0) return `${indent}${el.openTagRaw}</${el.name}>`;
  if (hasInlineMixedContent(el.children)) {
    return `${indent}${formatXmlElementMinified(el)}`;
  }

  let hasNonText = false;
  let textOnly = '';
  for (const child of el.children) {
    if (child.kind !== 'text') {
      hasNonText = true;
      break;
    }
    textOnly += child.text;
  }
  if (!hasNonText) {
    const trimmedText = textOnly.trim();
    if (!trimmedText) return `${indent}${el.openTagRaw}</${el.name}>`;
    if (trimmedText.indexOf('\n') === -1 && trimmedText.indexOf('\r') === -1 && trimmedText.length <= 120) {
      return `${indent}${el.openTagRaw}${trimmedText}</${el.name}>`;
    }
    return `${indent}${el.openTagRaw}\n${indent}  ${trimmedText}\n${indent}</${el.name}>`;
  }

  const childIndent = '  '.repeat(depth + 1);
  const formattedChildren = el.children
    .filter((child) => child.kind !== 'text')
    .map((child) => (
      child.kind === 'element'
        ? formatXmlElementPretty(child, depth + 1)
        : `${childIndent}${child.raw}`
    ));
  return `${indent}${el.openTagRaw}\n${formattedChildren.join('\n')}\n${indent}</${el.name}>`;
}

export function parseSmartXml(trimmed: string): SmartXml | null {
  return parseXmlDocument(trimmed) !== null ? { kind: 'xml' } : null;
}

export function formatSmartXml(raw: string, mode: 'pretty' | 'minified'): string | null {
  if (!raw || raw.length > MAX_SMART_XML_CHARS) return null;
  const { trimmed } = trimClassifyNoiseBounds(raw);
  const doc = parseXmlDocument(trimmed);
  if (!doc) return null;

  const formatted = mode === 'minified'
    ? [
      ...doc.prolog.map((node) => node.raw),
      formatXmlElementMinified(doc.root),
      ...doc.epilog.map((node) => node.raw),
    ].join('')
    : [
      ...doc.prolog.map((node) => node.raw),
      formatXmlElementPretty(doc.root, 0),
      ...doc.epilog.map((node) => node.raw),
    ].join('\n');

  return formatted === trimmed ? trimmed : formatted;
}
