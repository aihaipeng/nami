import { memo, useEffect, useId, useMemo, useRef, useState, type ComponentType, type CSSProperties, type ReactNode } from 'react';
import { Braces, Clock, Code2, Database, Folder, Image, KeyRound, Terminal, Type } from 'lucide-react';
import { BuiltinBrandIcon, resolveBuiltinBrand } from './BrandIcons';
import {
  classifyPlainTextKind,
  recognizeClipboardText,
  type PlainTextVisualKind,
  type RecognizedText,
  type TextRecognitionResult,
} from './contentRecognition';
import { resolveEmailIconSpec } from './emailIcons';
import {
  canonicalFaviconHost,
  getFaviconEpoch,
  markFaviconFailed,
  mediaFaviconUrl,
  requestFavicon,
  useFaviconStatus,
} from './linkPreview';
import { extractTruncatedLinkDisplay, type TruncatedLinkDisplay } from './textClassify';
import {
  formatListTitle,
  hasAtLeastUnicodeScalars,
  splitLargeDetailChunks,
  splitMiddleTruncate,
  stripUnsafeTitleScalars,
  truncatePreviewByParagraphBytes,
} from './previewText';
import { TEXT_SUMMARY_MAX_CHARS } from './openTarget';
import type { ClipboardTextSubtype } from './useClipboard';

export interface ListTextDisplay {
  recognized: TextRecognitionResult;
  match: RecognizedText;
  linkParts: TruncatedLinkDisplay | null;
  summaryTruncated: boolean;
}

/**
 * Resolves a list-row text summary against backend `textSubtype`:
 * - When a 256-char summary carries no backend `textSubtype`, suppresses link/email/color
 *   false upgrades so truncated multi-line text never renders as a Link in the list.
 * - When backend verified `textSubtype === 'link'`, preserves host/preview metadata even if
 *   the summary was truncated mid-path or mid-query.
 */
export function resolveListTextDisplay(
  text: string,
  textSubtype: ClipboardTextSubtype | undefined,
  summaryTruncated: boolean,
): ListTextDisplay {
  const recognized = recognizeClipboardText(text, summaryTruncated);
  const { leading, trimmed, trailing } = recognized;
  const suppressedByTruncation = textSubtype === undefined
    && summaryTruncated
    && (recognized.match.kind === 'link' || recognized.match.kind === 'email' || recognized.match.kind === 'color');
  const match: RecognizedText = suppressedByTruncation
    ? { kind: classifyPlainTextKind(trimmed, true) }
    : recognized.match;

  let linkParts: TruncatedLinkDisplay | null = null;
  if (match.kind === 'link') {
    linkParts = {
      leading,
      trailing,
      prefix: match.prefix,
      host: match.host,
      rest: match.rest,
      canonicalHost: match.canonicalHost,
      httpPreviewable: match.httpPreviewable,
    };
  } else if (textSubtype === 'link') {
    linkParts = extractTruncatedLinkDisplay(text);
  }

  return { recognized, match, linkParts, summaryTruncated };
}

export function renderMiddleTruncatedTitle(text: string): ReactNode {
  const parts = splitMiddleTruncate(text);
  if (!parts) return text;
  return (
    <span className="clipboard-row-middle-truncate">
      <span className="clipboard-row-truncate-start">{parts[0]}</span>
      <span className="clipboard-row-truncate-end">{parts[1]}</span>
    </span>
  );
}

function renderListTextContent(text: string, display: ListTextDisplay): ReactNode {
  const { recognized: { leading, trailing }, match, linkParts } = display;
  if (linkParts) {
    const cleanLeading = collapseSingleLine(linkParts.leading);
    const cleanTrailing = collapseSingleLine(linkParts.trailing);
    const restParts = linkParts.rest ? splitMiddleTruncate(linkParts.rest, 10) : null;
    if (restParts) {
      return (
        <span className="clipboard-row-middle-truncate">
          <span className="clipboard-row-truncate-start">
            {cleanLeading}
            {linkParts.prefix && <span className="clipboard-link-muted">{linkParts.prefix}</span>}
            <span className="clipboard-link-host">{linkParts.host}</span>
            <span className="clipboard-link-rest">{restParts[0]}</span>
          </span>
          <span className="clipboard-link-rest clipboard-row-truncate-end">
            {restParts[1]}
            {cleanTrailing}
          </span>
        </span>
      );
    }
    return (
      <>
        {cleanLeading}
        {linkParts.prefix && <span className="clipboard-link-muted">{linkParts.prefix}</span>}
        <span className="clipboard-link-host">{linkParts.host}</span>
        {linkParts.rest && <span className="clipboard-link-rest">{linkParts.rest}</span>}
        {cleanTrailing}
      </>
    );
  }
  if (match.kind === 'email') {
    return (
      <>
        {collapseSingleLine(leading)}
        {match.prefix && <span className="clipboard-link-muted">{match.prefix}</span>}
        <span className="clipboard-link-host">{match.local}</span>
        <span className="clipboard-link-muted">@</span>
        <span>{match.domain}</span>
        {collapseSingleLine(trailing)}
      </>
    );
  }
  const formatted = formatListTitle(text);
  // Backend-truncated summaries (>= 256 scalars) end mid-document rather than at the true tail,
  // so native end ellipsis keeps 100% of row width for continuous content and saves 3 DOM spans.
  return display.summaryTruncated ? formatted : renderMiddleTruncatedTitle(formatted);
}

function collapseSingleLine(text: string): string {
  return stripUnsafeTitleScalars(text).replace(/[\r\n]+/g, ' ');
}

let sharedIconObserver: IntersectionObserver | null = null;
let sharedIconObserverCtor: typeof IntersectionObserver | null = null;
const iconVisibilityCallbacks = new WeakMap<Element, () => void>();

function getSharedIconObserver(): IntersectionObserver | null {
  if (typeof IntersectionObserver === 'undefined') return null;
  if (sharedIconObserver && sharedIconObserverCtor === IntersectionObserver) {
    return sharedIconObserver;
  }
  sharedIconObserver?.disconnect();
  sharedIconObserverCtor = IntersectionObserver;
  sharedIconObserver = new IntersectionObserver((entries, observer) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      const onVisible = iconVisibilityCallbacks.get(entry.target);
      observer.unobserve(entry.target);
      iconVisibilityCallbacks.delete(entry.target);
      onVisible?.();
    }
  });
  return sharedIconObserver;
}

function useIconVisible(enabled: boolean) {
  const ref = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    if (!enabled) {
      setVisible(false);
      return;
    }
    const observer = getSharedIconObserver();
    if (!observer) {
      setVisible(true);
      return;
    }
    const element = ref.current;
    if (!element) return;
    iconVisibilityCallbacks.set(element, () => setVisible(true));
    observer.observe(element);
    return () => {
      iconVisibilityCallbacks.delete(element);
      observer.unobserve(element);
    };
  }, [enabled]);

  return { ref, visible };
}

const LinkRowIcon = memo(function LinkRowIcon({
  rawHost,
  httpPreviewable = true,
  native,
  active,
  linkPreviewEnabled,
}: {
  rawHost: string | null;
  httpPreviewable?: boolean;
  native: boolean;
  active: boolean;
  linkPreviewEnabled: boolean;
}) {
  const canonicalHost = useMemo(
    () => (httpPreviewable && rawHost ? canonicalFaviconHost(rawHost) : null),
    [httpPreviewable, rawHost],
  );
  const allowVisual = httpPreviewable && linkPreviewEnabled;
  const builtinBrand = allowVisual ? resolveBuiltinBrand(canonicalHost) : null;
  const shouldFetchRemote = allowVisual && !builtinBrand && native && active && canonicalHost !== null;
  const { ref, visible } = useIconVisible(shouldFetchRemote);
  const status = useFaviconStatus(shouldFetchRemote ? canonicalHost : null);

  useEffect(() => {
    if (shouldFetchRemote && visible && canonicalHost && status === 'idle') {
      requestFavicon(canonicalHost);
    }
  }, [shouldFetchRemote, visible, canonicalHost, status]);

  if (builtinBrand) {
    return (
      <span className="clipboard-row-icon clipboard-row-icon-brand" data-icon-kind="brand" aria-hidden="true">
        <BuiltinBrandIcon brand={builtinBrand} />
      </span>
    );
  }

  if (shouldFetchRemote && canonicalHost && status === 'ready') {
    const src = mediaFaviconUrl(canonicalHost, getFaviconEpoch());
    return (
      <span ref={ref} className="clipboard-row-icon clipboard-row-icon-favicon" data-icon-kind="favicon" aria-hidden="true">
        <img
          src={src}
          alt=""
          decoding="async"
          draggable={false}
          className="clipboard-favicon-img"
          onError={() => markFaviconFailed(canonicalHost)}
        />
      </span>
    );
  }

  if (shouldFetchRemote && canonicalHost && status === 'loading') {
    return (
      <span
        ref={ref}
        className="clipboard-row-icon clipboard-row-icon-loading"
        data-icon-kind="favicon-loading"
        aria-hidden="true"
      />
    );
  }

  return (
    <span ref={ref} className="clipboard-row-icon clipboard-row-icon-link" data-icon-kind="link" aria-hidden="true">
      <LinkFallbackSvg />
    </span>
  );
});

function LinkFallbackSvg() {
  const id = useId();
  const darkGrad = `${id}-dark`;
  const lightGrad = `${id}-light`;
  const upperShade = `${id}-upper-shade`;
  const lowerShade = `${id}-lower-shade`;
  return (
    <svg className="clipboard-link-svg" viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id={darkGrad} x1="2" y1="8" x2="15" y2="16" gradientUnits="userSpaceOnUse">
          <stop offset="0%" className="clipboard-link-dark-start" stopColor="#75757A" />
          <stop offset="100%" className="clipboard-link-dark-end" stopColor="#55555A" />
        </linearGradient>
        <linearGradient id={lightGrad} x1="9" y1="8" x2="22" y2="16" gradientUnits="userSpaceOnUse">
          <stop offset="0%" className="clipboard-link-light-start" stopColor="#A7A7AE" />
          <stop offset="100%" className="clipboard-link-light-end" stopColor="#86868D" />
        </linearGradient>
        <linearGradient id={upperShade} x1="6.4" y1="8.5" x2="14.8" y2="12" gradientUnits="userSpaceOnUse">
          <stop offset="0%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0" />
          <stop offset="28%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0.42" />
          <stop offset="72%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0.42" />
          <stop offset="100%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0" />
        </linearGradient>
        <linearGradient id={lowerShade} x1="9.2" y1="12" x2="17.6" y2="15.5" gradientUnits="userSpaceOnUse">
          <stop offset="0%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0" />
          <stop offset="28%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0.36" />
          <stop offset="72%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0.36" />
          <stop offset="100%" className="clipboard-link-shade" stopColor="#18181B" stopOpacity="0" />
        </linearGradient>
      </defs>
      <g transform="rotate(-45 12 12)">
        <rect x="1.8" y="8.5" width="13" height="7" rx="3.5" stroke={`url(#${darkGrad})`} strokeWidth="3.4" />
        <path d="M6.4 8.5 H11.3 A3.5 3.5 0 0 1 14.8 12" stroke={`url(#${upperShade})`} strokeWidth="3.4" />
        <rect x="9.2" y="8.5" width="13" height="7" rx="3.5" stroke={`url(#${lightGrad})`} strokeWidth="3.4" />
        <path d="M9.2 12 A3.5 3.5 0 0 0 12.7 15.5 H17.6" stroke={`url(#${lowerShade})`} strokeWidth="3.4" />
        <path d="M9.6 15.5 H11.3 A3.5 3.5 0 0 0 14.8 12" stroke={`url(#${darkGrad})`} strokeWidth="3.4" />
      </g>
    </svg>
  );
}

const EmailRowIcon = memo(function EmailRowIcon({ domain }: { domain: string | null }) {
  const { provider, src, badge } = resolveEmailIconSpec(domain);
  const size = badge ? 22 : 21;
  const wrapperClass = badge
    ? 'clipboard-row-icon clipboard-row-icon-email-badge'
    : 'clipboard-row-icon clipboard-row-icon-email';
  const imgClass = badge
    ? 'clipboard-email-img clipboard-email-badge'
    : 'clipboard-email-img';

  return (
    <span
      className={wrapperClass}
      data-icon-kind="email"
      data-email-provider={provider ?? undefined}
      aria-hidden="true"
    >
      <img
        src={src}
        alt=""
        width={size}
        height={size}
        decoding="async"
        draggable={false}
        className={imgClass}
      />
    </span>
  );
});

const TEXT_KIND_ICONS: Record<Exclude<PlainTextVisualKind, 'plain'>, ComponentType<{ className?: string }>> = {
  json: Braces,
  terminal: Terminal,
  sql: Database,
  token: KeyRound,
  time: Clock,
  code: Code2,
};

export const ClipboardRowTypeIcon = memo(function ClipboardRowTypeIcon({
  kind,
  match,
  textSubtype,
  linkHost,
  linkHttpPreviewable,
  native = false,
  active = true,
  linkPreviewEnabled = true,
}: {
  kind: 'text' | 'image' | 'files';
  match?: RecognizedText;
  textSubtype?: ClipboardTextSubtype;
  linkHost?: string | null;
  linkHttpPreviewable?: boolean;
  native?: boolean;
  active?: boolean;
  linkPreviewEnabled?: boolean;
}) {
  if (kind === 'image') {
    return (
      <span className="clipboard-row-icon" data-icon-kind="image" aria-hidden="true">
        <Image className="clipboard-row-icon-svg" />
      </span>
    );
  }
  if (kind === 'files') {
    return (
      <span className="clipboard-row-icon" data-icon-kind="files" aria-hidden="true">
        <Folder className="clipboard-row-icon-svg" />
      </span>
    );
  }

  if (match?.kind === 'color') {
    return (
      <span className="clipboard-row-icon" data-icon-kind="color" aria-hidden="true">
        <span
          className="clipboard-row-color-swatch"
          data-alpha={match.hasAlpha || undefined}
          style={{ '--swatch-color': match.cssColor } as CSSProperties}
        />
      </span>
    );
  }

  if (match?.kind === 'link' || textSubtype === 'link') {
    const rawHost = linkHost !== undefined ? linkHost : (match?.kind === 'link' ? match.canonicalHost : null);
    const httpPreviewable = linkHttpPreviewable !== undefined
      ? linkHttpPreviewable
      : (match?.kind === 'link' ? match.httpPreviewable : true);
    return (
      <LinkRowIcon
        rawHost={rawHost}
        httpPreviewable={httpPreviewable}
        native={native}
        active={active}
        linkPreviewEnabled={linkPreviewEnabled}
      />
    );
  }

  if (match?.kind === 'email' || textSubtype === 'email') {
    return <EmailRowIcon domain={match?.kind === 'email' ? match.domain : null} />;
  }

  if (match && match.kind in TEXT_KIND_ICONS) {
    const kindKey = match.kind as Exclude<PlainTextVisualKind, 'plain'>;
    const Icon = TEXT_KIND_ICONS[kindKey];
    return (
      <span className="clipboard-row-icon" data-icon-kind={kindKey} aria-hidden="true">
        <Icon className="clipboard-row-icon-svg" />
      </span>
    );
  }

  return (
    <span className="clipboard-row-icon" data-icon-kind="text" aria-hidden="true">
      <Type className="clipboard-row-icon-svg" />
    </span>
  );
});

export const ClipboardTextPreview = memo(function ClipboardTextPreview({
  text,
  className,
  as = 'span',
  layout = 'detail',
  filePreviewMode,
  textSubtype,
  summaryTruncated,
  recognized,
  native = false,
  active = true,
  linkPreviewEnabled = true,
  'data-tauri-drag-region': dragRegion,
}: {
  text: string;
  className: string;
  as?: 'span' | 'div';
  layout?: 'list' | 'detail';
  filePreviewMode?: 'code' | 'prose';
  textSubtype?: ClipboardTextSubtype;
  summaryTruncated?: boolean;
  recognized?: TextRecognitionResult | null;
  native?: boolean;
  active?: boolean;
  linkPreviewEnabled?: boolean;
  'data-tauri-drag-region'?: string;
}) {
  const listDisplay = useMemo(
    () => (layout === 'list'
      ? resolveListTextDisplay(
        text,
        textSubtype,
        summaryTruncated ?? hasAtLeastUnicodeScalars(text, TEXT_SUMMARY_MAX_CHARS),
      )
      : null),
    [layout, text, textSubtype, summaryTruncated],
  );
  const detailRecognized = useMemo(
    () => (layout === 'list' || filePreviewMode ? null : recognized ?? recognizeClipboardText(text)),
    [layout, filePreviewMode, recognized, text],
  );
  const detailPreview = useMemo(() => {
    if (layout === 'list') return null;
    if (!filePreviewMode) {
      if (!detailRecognized) return null;
      const { kind } = detailRecognized.match;
      if (kind === 'color' || kind === 'link' || kind === 'email') return null;
    }
    const { text: capped } = truncatePreviewByParagraphBytes(text);
    return { text: capped, chunks: splitLargeDetailChunks(capped) };
  }, [layout, filePreviewMode, detailRecognized, text]);
  const Tag = as;

  if (filePreviewMode) {
    if (detailPreview?.chunks) {
      return (
        <Tag className={className} data-file-preview={filePreviewMode} data-tauri-drag-region={dragRegion}>
          {detailPreview.chunks.map((chunk, index) => (
            <div
              key={index}
              className="clipboard-detail-chunk"
              style={{ '--chunk-lines': chunk.lines } as CSSProperties}
            >
              {chunk.text}
            </div>
          ))}
        </Tag>
      );
    }
    return (
      <Tag className={className} data-file-preview={filePreviewMode} data-tauri-drag-region={dragRegion}>
        {detailPreview ? detailPreview.text : text}
      </Tag>
    );
  }

  if (listDisplay) {
    const { match, linkParts } = listDisplay;
    const effectiveKind = textSubtype ?? (match.kind !== 'plain' ? match.kind : undefined);

    return (
      <Tag className="clipboard-row-entry" data-content-kind={effectiveKind} data-tauri-drag-region={dragRegion}>
        <ClipboardRowTypeIcon
          kind="text"
          match={match}
          textSubtype={textSubtype}
          linkHost={linkParts?.canonicalHost}
          linkHttpPreviewable={linkParts?.httpPreviewable}
          native={native}
          active={active}
          linkPreviewEnabled={linkPreviewEnabled}
        />
        <span className={`${className} clipboard-row-entry-text`} data-content-kind={effectiveKind}>
          {renderListTextContent(text, listDisplay)}
        </span>
      </Tag>
    );
  }

  const { leading, trailing, match } = detailRecognized!;
  const kind = match.kind === 'plain' ? undefined : match.kind;

  if (match.kind === 'color') {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {text}
      </Tag>
    );
  }

  if (match.kind === 'link') {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {leading}
        {match.prefix && <span className="clipboard-link-muted">{match.prefix}</span>}
        <span className="clipboard-link-host">{match.host}</span>
        {match.rest && <span className="clipboard-link-rest">{match.rest}</span>}
        {trailing}
      </Tag>
    );
  }

  if (match.kind === 'email') {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {leading}
        {match.prefix && <span className="clipboard-link-muted">{match.prefix}</span>}
        <span className="clipboard-link-host">{match.local}</span>
        <span className="clipboard-link-muted">@</span>
        <span>{match.domain}</span>
        {trailing}
      </Tag>
    );
  }

  if (detailPreview?.chunks) {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {detailPreview.chunks.map((chunk, index) => (
          <div
            key={index}
            className="clipboard-detail-chunk"
            style={{ '--chunk-lines': chunk.lines } as CSSProperties}
          >
            {chunk.text}
          </div>
        ))}
      </Tag>
    );
  }

  return (
    <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
      {detailPreview ? detailPreview.text : text}
    </Tag>
  );
});
