import { useEffect, useMemo, useState, type MouseEvent } from 'react';

const ALLOWED_TAGS = new Set([
  'a', 'b', 'blockquote', 'br', 'caption', 'code', 'dd', 'del', 'div', 'dl', 'dt',
  'em', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'hr', 'i', 'ins', 'li', 'mark', 'ol',
  'p', 'pre', 's', 'span', 'strong', 'sub', 'sup', 'table', 'tbody', 'td', 'tfoot',
  'th', 'thead', 'tr', 'u', 'ul',
]);

const DROP_SUBTREE_TAGS = new Set([
  'applet', 'audio', 'button', 'canvas', 'embed', 'form', 'frame', 'frameset', 'head',
  'iframe', 'img', 'input', 'link', 'map', 'math', 'meta', 'noscript', 'object',
  'option', 'optgroup', 'picture', 'script', 'select', 'source', 'style', 'svg',
  'template', 'textarea', 'title', 'track', 'video',
]);

const SAFE_COLOR_KEYWORD_RGB: Record<string, [number, number, number, number]> = {
  transparent: [0, 0, 0, 0],
  black: [0, 0, 0, 1],
  white: [255, 255, 255, 1],
  red: [255, 0, 0, 1],
  green: [0, 128, 0, 1],
  blue: [0, 0, 255, 1],
  yellow: [255, 255, 0, 1],
  orange: [255, 165, 0, 1],
  purple: [128, 0, 128, 1],
  pink: [255, 192, 203, 1],
  gray: [128, 128, 128, 1],
  grey: [128, 128, 128, 1],
  silver: [192, 192, 192, 1],
  maroon: [128, 0, 0, 1],
  navy: [0, 0, 128, 1],
  teal: [0, 128, 128, 1],
  olive: [128, 128, 0, 1],
  aqua: [0, 255, 255, 1],
  cyan: [0, 255, 255, 1],
  magenta: [255, 0, 255, 1],
  fuchsia: [255, 0, 255, 1],
  lime: [0, 255, 0, 1],
  brown: [165, 42, 42, 1],
  gold: [255, 215, 0, 1],
  indigo: [75, 0, 130, 1],
  violet: [238, 130, 238, 1],
};

function isSafeColor(value: string) {
  if (/^#([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(value)) return true;
  if (/^(rgba?|hsla?)\([0-9\s,./%+-]+\)$/i.test(value)) return true;
  return Object.prototype.hasOwnProperty.call(SAFE_COLOR_KEYWORD_RGB, value);
}

function parseColorRgba(value: string): [number, number, number, number] | null {
  const kw = SAFE_COLOR_KEYWORD_RGB[value];
  if (kw) return kw;
  if (value.startsWith('#')) {
    const hex = value.slice(1);
    if (hex.length === 3 || hex.length === 4) {
      const r = parseInt(hex[0] + hex[0], 16);
      const g = parseInt(hex[1] + hex[1], 16);
      const b = parseInt(hex[2] + hex[2], 16);
      const a = hex.length === 4 ? parseInt(hex[3] + hex[3], 16) / 255 : 1;
      return [r, g, b, a];
    }
    if (hex.length === 6 || hex.length === 8) {
      const r = parseInt(hex.slice(0, 2), 16);
      const g = parseInt(hex.slice(2, 4), 16);
      const b = parseInt(hex.slice(4, 6), 16);
      const a = hex.length === 8 ? parseInt(hex.slice(6, 8), 16) / 255 : 1;
      return [r, g, b, a];
    }
    return null;
  }
  const rgbMatch = /^rgba?\(([^)]+)\)$/i.exec(value);
  if (rgbMatch) {
    const tokens = rgbMatch[1].replace(/\//g, ' ').split(/[\s,]+/).filter(Boolean);
    if (tokens.length < 3 || tokens.length > 4) return null;
    const ch = (token: string) => token.endsWith('%')
      ? Math.max(0, Math.min(255, parseFloat(token) * 2.55))
      : Math.max(0, Math.min(255, parseFloat(token)));
    const r = ch(tokens[0]);
    const g = ch(tokens[1]);
    const b = ch(tokens[2]);
    const a = tokens[3] === undefined ? 1 : (tokens[3].endsWith('%') ? parseFloat(tokens[3]) / 100 : parseFloat(tokens[3]));
    if ([r, g, b, a].some((n) => !Number.isFinite(n))) return null;
    return [r, g, b, Math.max(0, Math.min(1, a))];
  }
  const hslMatch = /^hsla?\(([^)]+)\)$/i.exec(value);
  if (hslMatch) {
    const tokens = hslMatch[1].replace(/\//g, ' ').split(/[\s,]+/).filter(Boolean);
    if (tokens.length < 3 || tokens.length > 4) return null;
    const h = ((parseFloat(tokens[0]) % 360) + 360) % 360;
    const s = Math.max(0, Math.min(100, parseFloat(tokens[1]))) / 100;
    const l = Math.max(0, Math.min(100, parseFloat(tokens[2]))) / 100;
    const a = tokens[3] === undefined ? 1 : (tokens[3].endsWith('%') ? parseFloat(tokens[3]) / 100 : parseFloat(tokens[3]));
    if ([h, s, l, a].some((n) => !Number.isFinite(n))) return null;
    const c = (1 - Math.abs(2 * l - 1)) * s;
    const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
    const m = l - c / 2;
    const [r1, g1, b1] = h < 60 ? [c, x, 0]
      : h < 120 ? [x, c, 0]
        : h < 180 ? [0, c, x]
          : h < 240 ? [0, x, c]
            : h < 300 ? [x, 0, c]
              : [c, 0, x];
    return [Math.round((r1 + m) * 255), Math.round((g1 + m) * 255), Math.round((b1 + m) * 255), Math.max(0, Math.min(1, a))];
  }
  return null;
}

function relativeLuminance([r, g, b]: [number, number, number, number]): number {
  const linear = (channel: number) => {
    const s = channel / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
}

function compositeOverSurface(
  [r, g, b, a]: [number, number, number, number],
  surface: [number, number, number],
): [number, number, number, number] {
  if (a >= 1) return [r, g, b, 1];
  return [
    r * a + surface[0] * (1 - a),
    g * a + surface[1] * (1 - a),
    b * a + surface[2] * (1 - a),
    1,
  ];
}

function contrastRatio(l1: number, l2: number): number {
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

const LIGHT_SURFACE: [number, number, number] = [243, 241, 236]; // Paper-50 #F3F1EC
const DARK_SURFACE: [number, number, number] = [22, 21, 19]; // Graphite-950 #161513
const LIGHT_SURFACE_LUM = relativeLuminance([...LIGHT_SURFACE, 1]);

function isLowContrastForeground(value: string, dark: boolean): boolean {
  const rgba = parseColorRgba(value);
  if (!rgba) return false;
  if (rgba[3] < 0.25) return true;
  const surface = dark ? DARK_SURFACE : LIGHT_SURFACE;
  const lum = relativeLuminance(compositeOverSurface(rgba, surface));
  return dark ? lum < 0.22 : contrastRatio(lum, LIGHT_SURFACE_LUM) < 2.8;
}

function contrastingInkForBg(bg: [number, number, number, number]): '#111111' | '#f5f5f5' {
  return relativeLuminance(bg) >= 0.4 ? '#111111' : '#f5f5f5';
}

function sanitizeInlineStyle(
  raw: string,
  dark: boolean,
  inheritedBg: [number, number, number, number] | null,
  inheritedFg: [number, number, number, number],
): {
  style: string | null;
  bg: [number, number, number, number] | null;
  fg: [number, number, number, number];
} {
  const surface = dark ? DARK_SURFACE : LIGHT_SURFACE;
  const decls: Array<{ prop: string; val: string }> = [];
  let ownBg: [number, number, number, number] | null = null;
  for (const decl of raw.split(';')) {
    const colon = decl.indexOf(':');
    if (colon <= 0) continue;
    const prop = decl.slice(0, colon).trim().toLowerCase();
    const val = decl.slice(colon + 1).replace(/!important\s*$/i, '').trim().toLowerCase();
    if (!val || val.length > 64 || /url|expression|import|var\(|\\|@/i.test(val)) continue;
    if (prop === 'background-color' && isSafeColor(val)) {
      const rgba = parseColorRgba(val);
      if (rgba && rgba[3] >= 0.35) {
        const base: [number, number, number] = inheritedBg
          ? [inheritedBg[0], inheritedBg[1], inheritedBg[2]]
          : surface;
        ownBg = compositeOverSurface(rgba, base);
      }
      decls.push({ prop, val });
    } else if (prop === 'color' && isSafeColor(val)) {
      decls.push({ prop, val });
    } else if (prop === 'font-weight' && (/^(normal|bold|bolder|lighter)$/.test(val) || /^[1-9]00$/.test(val))) {
      decls.push({ prop, val });
    } else if (prop === 'font-style' && /^(normal|italic|oblique)$/.test(val)) {
      decls.push({ prop, val });
    } else if (prop === 'text-decoration' && val.split(/\s+/).every((t) => /^(none|underline|line-through|overline)$/.test(t))) {
      decls.push({ prop, val });
    } else if (prop === 'text-align' && /^(left|right|center|justify)$/.test(val)) {
      decls.push({ prop, val });
    }
  }
  const effectiveBg = ownBg ?? inheritedBg;
  const parts: string[] = [];
  let hasExplicitColor = false;
  let effectiveFg = inheritedFg;
  for (const { prop, val } of decls) {
    if (prop === 'color') {
      if (!effectiveBg) {
        if (isLowContrastForeground(val, dark)) continue;
        const rgba = parseColorRgba(val);
        if (rgba) effectiveFg = compositeOverSurface(rgba, surface);
        hasExplicitColor = true;
        parts.push(`${prop}:${val}`);
      } else {
        const rgba = parseColorRgba(val);
        const bgLum = relativeLuminance(effectiveBg);
        const fgRgba = rgba ? compositeOverSurface(rgba, [effectiveBg[0], effectiveBg[1], effectiveBg[2]]) : null;
        if (!rgba || rgba[3] < 0.25 || (fgRgba && contrastRatio(relativeLuminance(fgRgba), bgLum) < 3.0)) {
          const ink = contrastingInkForBg(effectiveBg);
          effectiveFg = ink === '#111111' ? [17, 17, 17, 1] : [245, 245, 245, 1];
          hasExplicitColor = true;
          parts.push(`color:${ink}`);
        } else {
          if (fgRgba) effectiveFg = fgRgba;
          hasExplicitColor = true;
          parts.push(`${prop}:${val}`);
        }
      }
      continue;
    }
    parts.push(`${prop}:${val}`);
  }
  if (!hasExplicitColor && ownBg) {
    if (contrastRatio(relativeLuminance(inheritedFg), relativeLuminance(ownBg)) < 3.0) {
      const ink = contrastingInkForBg(ownBg);
      effectiveFg = ink === '#111111' ? [17, 17, 17, 1] : [245, 245, 245, 1];
      parts.push(`color:${ink}`);
    }
  }
  return { style: parts.length ? parts.join(';') : null, bg: effectiveBg, fg: effectiveFg };
}

function sanitizeHref(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 4096 || /[\x00-\x1f\x7f]/.test(trimmed)) return null;
  return /^(https?:\/\/|mailto:)/i.test(trimmed) ? trimmed : null;
}

export function sanitizeRichHtmlFragment(html: string, dark = false): string {
  if (!html || typeof DOMParser === 'undefined') return '';
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const out = document.implementation.createHTMLDocument('');
  const rootFg: [number, number, number, number] = dark ? [245, 245, 245, 1] : [17, 17, 17, 1];

  function appendNormalizedChildren(
    parent: Element,
    inListContainer: boolean,
    children: NodeListOf<ChildNode> | ChildNode[],
    depth: number,
    inheritedBg: [number, number, number, number] | null,
    inheritedFg: [number, number, number, number],
  ) {
    let syntheticList: Element | null = null;
    let pendingWhitespace: Node[] = [];

    const flushSyntheticList = () => {
      syntheticList = null;
      for (const ws of pendingWhitespace) parent.appendChild(ws);
      pendingWhitespace = [];
    };

    const appendItem = (item: Node) => {
      if (item.nodeType === Node.DOCUMENT_FRAGMENT_NODE) {
        for (const child of Array.from(item.childNodes)) {
          appendItem(child);
        }
        return;
      }
      if (!inListContainer && item.nodeType === Node.ELEMENT_NODE && (item as Element).tagName.toLowerCase() === 'li') {
        if (!syntheticList) {
          syntheticList = out.createElement('ul');
          parent.appendChild(syntheticList);
        }
        for (const ws of pendingWhitespace) syntheticList.appendChild(ws);
        pendingWhitespace = [];
        syntheticList.appendChild(item);
        return;
      }
      if (syntheticList && item.nodeType === Node.TEXT_NODE && !/\S/.test(item.textContent ?? '')) {
        pendingWhitespace.push(item);
        return;
      }
      flushSyntheticList();
      parent.appendChild(item);
    };

    for (const child of Array.from(children)) {
      const cloned = cloneNode(child, depth, inheritedBg, inheritedFg, inListContainer);
      if (cloned) appendItem(cloned);
    }
    flushSyntheticList();
  }

  function cloneNode(
    node: Node,
    depth: number,
    inheritedBg: [number, number, number, number] | null,
    inheritedFg: [number, number, number, number],
    inListContainer: boolean,
  ): Node | null {
    if (depth > 64) return null;
    if (node.nodeType === Node.TEXT_NODE) {
      return out.createTextNode(node.textContent ?? '');
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return null;
    const el = node as Element;
    const tag = el.tagName.toLowerCase();
    if (DROP_SUBTREE_TAGS.has(tag)) return null;
    if (!ALLOWED_TAGS.has(tag)) {
      const fragment = out.createDocumentFragment();
      for (const child of Array.from(el.childNodes)) {
        const cloned = cloneNode(child, depth + 1, inheritedBg, inheritedFg, inListContainer);
        if (cloned) fragment.appendChild(cloned);
      }
      return fragment;
    }
    const clean = out.createElement(tag);
    if (tag === 'a') {
      const href = sanitizeHref(el.getAttribute('href') ?? '');
      if (href) {
        clean.setAttribute('href', href);
        clean.setAttribute('rel', 'noopener noreferrer');
      }
    } else if (tag === 'td' || tag === 'th') {
      for (const attr of ['colspan', 'rowspan'] as const) {
        const value = Number(el.getAttribute(attr));
        if (Number.isInteger(value) && value >= 1 && value <= 100) {
          clean.setAttribute(attr, String(value));
        }
      }
    }
    const style = el.getAttribute('style');
    let nextBg: [number, number, number, number] | null = tag === 'mark' ? [255, 255, 0, 1] : inheritedBg;
    let nextFg: [number, number, number, number] = tag === 'mark' ? [17, 17, 17, 1] : inheritedFg;
    if (style) {
      const sanitized = sanitizeInlineStyle(style, dark, nextBg, nextFg);
      nextBg = sanitized.bg;
      nextFg = sanitized.fg;
      if (sanitized.style) clean.setAttribute('style', sanitized.style);
    }
    const childInListContainer = tag === 'ul' || tag === 'ol'
      ? true
      : (tag === 'li' || tag === 'blockquote' || tag === 'td' || tag === 'th' || tag === 'table' || tag === 'caption')
        ? false
        : inListContainer;
    appendNormalizedChildren(clean, childInListContainer, el.childNodes, depth + 1, nextBg, nextFg);
    return clean;
  }

  const container = out.createElement('div');
  appendNormalizedChildren(container, false, doc.body.childNodes, 0, null, rootFg);
  return container.innerHTML;
}

function resolveDarkAppearance(): boolean {
  if (typeof document !== 'undefined') {
    const mode = document.documentElement.dataset.appearance;
    if (mode === 'dark') return true;
    if (mode === 'light') return false;
  }
  return typeof window !== 'undefined' && typeof window.matchMedia === 'function'
    ? window.matchMedia('(prefers-color-scheme: dark)').matches
    : false;
}

function usePrefersDark() {
  const [dark, setDark] = useState(resolveDarkAppearance);
  useEffect(() => {
    const sync = () => setDark(resolveDarkAppearance());
    sync();
    const query = typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia('(prefers-color-scheme: dark)')
      : null;
    query?.addEventListener('change', sync);
    const observer = typeof MutationObserver !== 'undefined' && typeof document !== 'undefined'
      ? new MutationObserver(sync)
      : null;
    observer?.observe(document.documentElement, { attributes: true, attributeFilter: ['data-appearance'] });
    return () => {
      query?.removeEventListener('change', sync);
      observer?.disconnect();
    };
  }, []);
  return dark;
}

export function ClipboardRichText({ html }: { html: string }) {
  const dark = usePrefersDark();
  const safeHtml = useMemo(() => sanitizeRichHtmlFragment(html, dark), [html, dark]);
  function onClick(event: MouseEvent<HTMLDivElement>) {
    if ((event.target as Element | null)?.closest('a')) {
      event.preventDefault();
    }
  }
  return (
    <div
      className="clipboard-detail-rich"
      data-tauri-drag-region="false"
      onClick={onClick}
      dangerouslySetInnerHTML={{ __html: safeHtml }}
    />
  );
}
