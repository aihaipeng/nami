import { Fragment, memo, useEffect, useMemo, useRef, useState, type ComponentType, type CSSProperties, type ReactNode } from 'react';
import { Braces, Clock, Code2, Folder, Image, KeyRound, Mail, Pipette, Table2, Terminal, Type } from 'lucide-react';
import {
  ApiTextIcon,
  FilePathTextIcon,
  IdTextIcon,
  IpTextIcon,
  MarkdownTextIcon,
  NumberTextIcon,
  SvgTextIcon,
  WebUrlIcon,
} from './TextKindIcons';
import { swatchTone } from './colorSwatch';
import {
  classifyPlainTextKind,
  recognizeClipboardText,
  type LocalPathPlatform,
  type PlainTextVisualKind,
  type RecognizedText,
  type TextRecognitionResult,
} from './contentRecognition';
import { MAX_INVISIBLE_MARKERS, tokenizeInvisibleCharacters } from './invisibleCharacters';
import {
  canonicalFaviconHost,
  getFaviconEpoch,
  markFaviconFailed,
  mediaFaviconUrl,
  requestFavicon,
  useFaviconRevision,
  useFaviconStatus,
} from './linkPreview';
import { extractTruncatedLinkDisplay, type TruncatedLinkDisplay } from './textClassify';
import { parseUrlQueryParams } from './smartUrlQuery';
import {
  formatListTitle,
  hasAtLeastUnicodeScalars,
  LIST_TITLE_MAX_SCALARS,
  PREVIEW_MAX_PARAGRAPH_BYTES,
  splitLargeDetailChunks,
  splitMiddleTruncate,
  stripUnsafeTitleScalars,
  truncatePreviewByParagraphBytes,
} from './previewText';
import { TEXT_SUMMARY_MAX_CHARS } from './openTarget';
import type { ClipboardTextSubtype } from './useClipboard';

type EmailIconsModule = typeof import('./emailIcons');
let cachedEmailIcons: EmailIconsModule | null = null;
let emailIconsPromise: Promise<EmailIconsModule> | null = null;

function loadEmailIcons(): Promise<EmailIconsModule> {
  if (cachedEmailIcons) return Promise.resolve(cachedEmailIcons);
  if (!emailIconsPromise) {
    emailIconsPromise = import('./emailIcons')
      .then((mod) => {
        cachedEmailIcons = mod;
        return mod;
      })
      .catch((error) => {
        emailIconsPromise = null;
        throw error;
      });
  }
  return emailIconsPromise;
}

// Keep these keys in sync with the Rust link preview query policy.
const SENSITIVE_QUERY_KEYS = new Set([
  'access_token', 'id_token', 'refresh_token', 'auth', 'auth_token', 'authorization',
  'api_key', 'apikey', 'x_api_key', 'secret', 'client_secret', 'password', 'passwd', 'pwd',
  'session', 'session_id', 'sessionid', 'sid', 'jwt', 'bearer', 'credential', 'credentials',
  'otp', 'code', 'reset_token', 'verify_token', 'magic_token', 'oauth_token', 'oauth_verifier',
  'private_token', 'passphrase', 'saml_response', 'samlresponse', 'client_assertion',
  'access_key', 'access_key_id', 'secret_key', 'csrf', 'xsrf',
]);
const COMPACT_SENSITIVE_QUERY_KEYS = new Set([...SENSITIVE_QUERY_KEYS].map((key) => key.replace(/_/g, '')));
const SIGNED_QUERY_KEYS = new Set([
  'token', 'sig', 'signature', 'hmac', 'key_pair_id', 'awsaccess_key_id', 'awsaccesskeyid',
  'google_access_id', 'x_amz_signature', 'x_amz_credential', 'x_amz_security_token',
  'x_goog_signature', 'x_goog_credential', 'x_goog_security_token', 'hdnea', 'hdnts', '__token__',
]);
const SENSITIVE_QUERY_SUFFIX = /_(?:token|secret|signature|apikey|api_key|password|passwd|credential)$/;

function isSensitiveQueryKey(key: string): boolean {
  return key.split(/[\[\]]/).some((part) => {
    const normalized = part.trim().toLowerCase().replace(/[-\s]/g, '_');
    return normalized.includes('%') || SENSITIVE_QUERY_KEYS.has(normalized)
      || COMPACT_SENSITIVE_QUERY_KEYS.has(normalized) || SIGNED_QUERY_KEYS.has(normalized)
      || SENSITIVE_QUERY_SUFFIX.test(normalized);
  });
}

function hasSensitiveFragmentParam(text: string): boolean {
  const hashIdx = text.indexOf('#');
  if (hashIdx < 0) return false;
  const rawHash = text.slice(hashIdx + 1);
  const queryIdx = rawHash.indexOf('?');
  const pairs = (queryIdx >= 0 ? rawHash.slice(queryIdx + 1) : rawHash).split('&');
  for (const pair of pairs) {
    if (!pair) continue;
    const eqIdx = pair.indexOf('=');
    const rawKey = eqIdx >= 0 ? pair.slice(0, eqIdx) : pair;
    if (!rawKey) continue;
    let key = rawKey;
    try {
      key = decodeURIComponent(rawKey.replace(/\+/g, ' '));
    } catch {
      return true;
    }
    if (isSensitiveQueryKey(key)) return true;
  }
  return false;
}

function canPrefetchLinkFavicon(text: string, truncated: boolean): boolean {
  // The missing suffix may contain an entire query, even when the summary contains no '?'.
  if (truncated) return false;
  const hasQuery = text.includes('?');
  const hasHash = text.includes('#');
  if (!hasQuery && !hasHash) return true;
  if (hasHash && hasSensitiveFragmentParam(text)) return false;
  if (!hasQuery) return true;
  const query = parseUrlQueryParams(text);
  return query !== null && !query.truncated && !query.params.some(({ key }) => isSensitiveQueryKey(key));
}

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
  platform?: LocalPathPlatform,
): ListTextDisplay {
  const recognized = recognizeClipboardText(text, summaryTruncated, { platform });
  const { leading, trimmed, trailing } = recognized;
  const suppressedByTruncation = textSubtype === undefined
    && summaryTruncated
    && (recognized.match.kind === 'link' || recognized.match.kind === 'email' || recognized.match.kind === 'color');
  const match: RecognizedText = suppressedByTruncation
    ? { kind: classifyPlainTextKind(trimmed, true, { rawTableInput: text, platform }) }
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

  // Without a path/query/fragment delimiter, the summary may end in the middle of the host.
  if (linkParts) {
    if (summaryTruncated && !linkParts.rest) linkParts.canonicalHost = null;
    linkParts.httpPreviewable &&= canPrefetchLinkFavicon(text, summaryTruncated);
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

export function renderListTextContent(text: string, display: ListTextDisplay): ReactNode {
  const { recognized: { leading, trimmed, trailing }, match, linkParts } = display;
  const keepPadding = Boolean(leading || trailing)
    && !display.summaryTruncated
    && !hasAtLeastUnicodeScalars(text, LIST_TITLE_MAX_SCALARS + 1);
  if (linkParts) {
    const cleanLeading = keepPadding ? collapseSingleLine(linkParts.leading) : '';
    const cleanTrailing = keepPadding ? collapseSingleLine(linkParts.trailing) : '';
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
        {keepPadding && collapseSingleLine(leading)}
        {match.prefix && <span className="clipboard-link-muted">{match.prefix}</span>}
        <span className="clipboard-link-host">{match.local}</span>
        <span className="clipboard-link-muted">@</span>
        <span>{match.domain}</span>
        {keepPadding && collapseSingleLine(trailing)}
      </>
    );
  }
  const formatted = formatListTitle(match.kind === 'color' ? trimmed : text);
  // Backend-truncated summaries (>= 256 scalars) end mid-document rather than at the true tail,
  // so native end ellipsis keeps 100% of row width for continuous content and saves 3 DOM spans.
  return display.summaryTruncated ? formatted : renderMiddleTruncatedTitle(formatted);
}

function collapseSingleLine(text: string): string {
  return stripUnsafeTitleScalars(text).replace(/[\r\n]+/g, ' ');
}

let sharedIconObserver: IntersectionObserver | null = null;
let sharedIconObserverCtor: typeof IntersectionObserver | null = null;
const iconVisibilityCallbacks = new WeakMap<Element, (visible: boolean) => void>();

function getSharedIconObserver(): IntersectionObserver | null {
  if (typeof IntersectionObserver === 'undefined') return null;
  if (sharedIconObserver && sharedIconObserverCtor === IntersectionObserver) {
    return sharedIconObserver;
  }
  sharedIconObserver?.disconnect();
  sharedIconObserverCtor = IntersectionObserver;
  sharedIconObserver = new IntersectionObserver((entries) => {
    for (const entry of entries) iconVisibilityCallbacks.get(entry.target)?.(entry.isIntersecting);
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
    iconVisibilityCallbacks.set(element, setVisible);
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
  const shouldFetchRemote = httpPreviewable && linkPreviewEnabled && native && active && canonicalHost !== null;
  const { ref, visible } = useIconVisible(shouldFetchRemote);
  const visibleHost = shouldFetchRemote && visible ? canonicalHost : null;
  const status = useFaviconStatus(visibleHost);
  const revision = useFaviconRevision(visibleHost);

  useEffect(() => {
    if (visibleHost && status === 'idle') requestFavicon(visibleHost);
  }, [visibleHost, status]);

  if (visibleHost && status === 'ready') {
    const epoch = getFaviconEpoch();
    const src = mediaFaviconUrl(visibleHost, epoch, revision);
    return (
      <span ref={ref} className="clipboard-row-icon clipboard-row-icon-favicon" data-icon-kind="favicon" aria-hidden="true">
        <img
          key={src}
          src={src}
          alt=""
          decoding="async"
          draggable={false}
          className="clipboard-favicon-img"
          onError={() => markFaviconFailed(visibleHost, epoch, revision)}
        />
      </span>
    );
  }

  return (
    <span ref={ref} className="clipboard-row-icon clipboard-row-icon-link" data-icon-kind="link" aria-hidden="true">
      <WebUrlIcon className="clipboard-row-icon-svg clipboard-link-svg" />
    </span>
  );
});

const EmailRowIcon = memo(function EmailRowIcon({ domain }: { domain: string | null }) {
  const [emailIcons, setEmailIcons] = useState<EmailIconsModule | null>(() => cachedEmailIcons);

  useEffect(() => {
    if (emailIcons) return;
    let mounted = true;
    void loadEmailIcons()
      .then((mod) => {
        if (mounted) setEmailIcons(mod);
      })
      .catch(() => {});
    return () => { mounted = false; };
  }, [emailIcons]);

  const spec = emailIcons ? emailIcons.resolveEmailIconSpec(domain) : null;

  return (
    <span
      className="clipboard-row-icon clipboard-row-icon-email"
      data-icon-kind="email"
      data-email-provider={spec?.provider ?? undefined}
      aria-hidden="true"
    >
      {spec ? (
        <img
          src={spec.src}
          alt=""
          width={22}
          height={22}
          decoding="async"
          draggable={false}
          className="clipboard-email-img"
        />
      ) : (
        <Mail className="clipboard-row-icon-svg" />
      )}
    </span>
  );
});

const TEXT_KIND_ICONS: Record<Exclude<PlainTextVisualKind, 'plain' | 'sql'>, ComponentType<{ className?: string }>> = {
  json: Braces,
  terminal: Terminal,
  token: KeyRound,
  time: Clock,
  code: Code2,
  markdown: MarkdownTextIcon,
  table: Table2,
  ip: IpTextIcon,
  id: IdTextIcon,
  number: NumberTextIcon,
  filePath: FilePathTextIcon,
  curl: ApiTextIcon,
  imageData: SvgTextIcon,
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
          data-swatch-tone={swatchTone(match.cssColor, match.hasAlpha)}
          style={{ '--swatch-color': match.cssColor } as CSSProperties}
        />
      </span>
    );
  }

  if (textSubtype === 'color') {
    return (
      <span className="clipboard-row-icon" data-icon-kind="color" aria-hidden="true">
        <Pipette className="clipboard-row-icon-svg" />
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

  if (match && match.kind !== 'plain') {
    const kindKey = match.kind === 'sql' ? 'code' : match.kind;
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

function renderInvisibleText(text: string, maxMarkers = MAX_INVISIBLE_MARKERS): { content: ReactNode; emittedMarkers: number } {
  if (maxMarkers <= 0) {
    return { content: text, emittedMarkers: 0 };
  }
  let emittedMarkers = 0;
  const nodes = tokenizeInvisibleCharacters(text, maxMarkers).map((token, index) => {
    if (token.kind === 'space') {
      emittedMarkers += 1;
      return <span key={index} className="clipboard-invis-space" data-invis="·">{' '}</span>;
    }
    if (token.kind === 'tab') {
      emittedMarkers += 1;
      return <span key={index} className="clipboard-invis-tab" data-invis="⇥">{'\t'}</span>;
    }
    if (token.kind === 'newline') {
      emittedMarkers += 1;
      return (
        <Fragment key={index}>
          <span className="clipboard-invis-newline" aria-hidden="true" />
          {token.text}
        </Fragment>
      );
    }
    return token.text;
  });
  return { content: emittedMarkers === 0 ? text : nodes, emittedMarkers };
}

export const ClipboardTextPreview = memo(function ClipboardTextPreview({
  text,
  className,
  as = 'span',
  layout = 'detail',
  filePreviewMode,
  textSubtype,
  summaryTruncated,
  recognized,
  showInvisible = false,
  native = false,
  active = true,
  linkPreviewEnabled = true,
  platform,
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
  showInvisible?: boolean;
  native?: boolean;
  active?: boolean;
  linkPreviewEnabled?: boolean;
  platform?: LocalPathPlatform;
  'data-tauri-drag-region'?: string;
}) {
  const listDisplay = useMemo(
    () => (layout === 'list'
      ? resolveListTextDisplay(
        text,
        textSubtype,
        summaryTruncated ?? hasAtLeastUnicodeScalars(text, TEXT_SUMMARY_MAX_CHARS),
        platform,
      )
      : null),
    [layout, text, textSubtype, summaryTruncated, platform],
  );
  const detailRecognized = useMemo(
    () => (layout === 'list' || filePreviewMode ? null : recognized ?? recognizeClipboardText(text, false, { platform })),
    [layout, filePreviewMode, recognized, text, platform],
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
  const showInvisibles = showInvisible && !filePreviewMode && detailPreview !== null;
  const invisibleChunks = useMemo(() => {
    if (!showInvisibles || !detailPreview?.chunks) return null;
    let remainingMarkers = MAX_INVISIBLE_MARKERS;
    return detailPreview.chunks.map((chunk, index, all) => {
      if (remainingMarkers <= 0) {
        return {
          content: chunk.text,
          trailingBreak: false,
        };
      }
      const { content, emittedMarkers } = renderInvisibleText(chunk.text, remainingMarkers);
      remainingMarkers = Math.max(0, remainingMarkers - emittedMarkers);
      const wantsTrailingBreak = index < all.length - 1 && !chunk.text.endsWith('\r');
      const trailingBreak = wantsTrailingBreak && remainingMarkers > 0;
      if (trailingBreak) {
        remainingMarkers -= 1;
      }
      return {
        content,
        trailingBreak,
      };
    });
  }, [showInvisibles, detailPreview]);
  const invisibleBody = useMemo(() => {
    if (!showInvisibles || !detailPreview || detailPreview.chunks) return null;
    return renderInvisibleText(detailPreview.text, MAX_INVISIBLE_MARKERS).content;
  }, [showInvisibles, detailPreview]);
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

  const { leading, trimmed, trailing, match } = detailRecognized!;
  const kind = match.kind === 'plain' ? undefined : match.kind;
  const richText = match.kind === 'link' || match.kind === 'email' || match.kind === 'color';
  // Give the recognized token priority over edge padding in the single rich-text block.
  const keepPadding = richText && Boolean(leading || trailing)
    && text.length <= PREVIEW_MAX_PARAGRAPH_BYTES
    && !truncatePreviewByParagraphBytes(text, PREVIEW_MAX_PARAGRAPH_BYTES, PREVIEW_MAX_PARAGRAPH_BYTES).truncated;

  if (match.kind === 'color') {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {keepPadding ? text : trimmed}
      </Tag>
    );
  }

  if (match.kind === 'link') {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {keepPadding && leading}
        {match.prefix && <span className="clipboard-link-muted">{match.prefix}</span>}
        <span className="clipboard-link-host">{match.host}</span>
        {match.rest && <span className="clipboard-link-rest">{match.rest}</span>}
        {keepPadding && trailing}
      </Tag>
    );
  }

  if (match.kind === 'email') {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {keepPadding && leading}
        {match.prefix && <span className="clipboard-link-muted">{match.prefix}</span>}
        <span className="clipboard-link-host">{match.local}</span>
        <span className="clipboard-link-muted">@</span>
        <span>{match.domain}</span>
        {keepPadding && trailing}
      </Tag>
    );
  }

  if (detailPreview?.chunks) {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {detailPreview.chunks.map((chunk, index) => {
          const invisible = invisibleChunks?.[index];
          return (
            <div
              key={index}
              className="clipboard-detail-chunk"
              style={{ '--chunk-lines': chunk.lines } as CSSProperties}
            >
              {invisible ? invisible.content : chunk.text}
              {invisible?.trailingBreak && <span className="clipboard-invis-newline" aria-hidden="true" />}
            </div>
          );
        })}
      </Tag>
    );
  }

  return (
    <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
      {invisibleBody ?? (detailPreview ? detailPreview.text : text)}
    </Tag>
  );
});
