import { useMemo, type MouseEvent } from 'react';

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

function sanitizeInlineStyle(raw: string): string | null {
  const parts: string[] = [];
  for (const decl of raw.split(';')) {
    const colon = decl.indexOf(':');
    if (colon <= 0) continue;
    const prop = decl.slice(0, colon).trim().toLowerCase();
    const val = decl.slice(colon + 1).replace(/!important\s*$/i, '').trim().toLowerCase();
    if (!val || val.length > 64 || /url|expression|import|var\(|\\|@/i.test(val)) continue;
    if (prop === 'font-weight' && (/^(normal|bold|bolder|lighter)$/.test(val) || /^[1-9]00$/.test(val))) {
      parts.push(`${prop}:${val}`);
    } else if (prop === 'font-style' && /^(normal|italic|oblique)$/.test(val)) {
      parts.push(`${prop}:${val}`);
    } else if (prop === 'text-decoration' && val.split(/\s+/).every((t) => /^(none|underline|line-through|overline)$/.test(t))) {
      parts.push(`${prop}:${val}`);
    } else if (prop === 'text-align' && /^(left|right|center|justify)$/.test(val)) {
      parts.push(`${prop}:${val}`);
    }
  }
  return parts.length ? parts.join(';') : null;
}

function sanitizeHref(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 4096 || /[\x00-\x1f\x7f]/.test(trimmed)) return null;
  return /^(https?:\/\/|mailto:)/i.test(trimmed) ? trimmed : null;
}

export function sanitizeRichHtmlFragment(html: string): string {
  if (!html || typeof DOMParser === 'undefined') return '';
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const out = document.implementation.createHTMLDocument('');

  function appendNormalizedChildren(
    parent: Element,
    inListContainer: boolean,
    children: NodeListOf<ChildNode> | ChildNode[],
    depth: number,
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
      const cloned = cloneNode(child, depth, inListContainer);
      if (cloned) appendItem(cloned);
    }
    flushSyntheticList();
  }

  function cloneNode(
    node: Node,
    depth: number,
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
        const cloned = cloneNode(child, depth + 1, inListContainer);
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
    if (style) {
      const sanitized = sanitizeInlineStyle(style);
      if (sanitized) clean.setAttribute('style', sanitized);
    }
    const childInListContainer = tag === 'ul' || tag === 'ol'
      ? true
      : (tag === 'li' || tag === 'blockquote' || tag === 'td' || tag === 'th' || tag === 'table' || tag === 'caption')
        ? false
        : inListContainer;
    appendNormalizedChildren(clean, childInListContainer, el.childNodes, depth + 1);
    return clean;
  }

  const container = out.createElement('div');
  appendNormalizedChildren(container, false, doc.body.childNodes, 0);
  return container.innerHTML;
}

export function ClipboardRichText({ html }: { html: string }) {
  const safeHtml = useMemo(() => sanitizeRichHtmlFragment(html), [html]);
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
