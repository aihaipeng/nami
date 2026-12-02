import { memo, useEffect, useId, useMemo, useRef, useState, type CSSProperties } from 'react';
import { Code2, Folder, Image, Type } from 'lucide-react';
import { BuiltinBrandIcon, resolveBuiltinBrand } from './BrandIcons';
import { recognizeClipboardText, type RecognizedText } from './contentRecognition';
import {
  canonicalFaviconHost,
  getFaviconEpoch,
  markFaviconFailed,
  mediaFaviconUrl,
  requestFavicon,
  useFaviconStatus,
  type FaviconProvider,
} from './linkPreview';
import type { ClipboardTextSubtype } from './useClipboard';

export function collapseSingleLine(text: string): string {
  return text.replace(/[\r\n]+/g, ' ');
}

function useIconVisible(enabled: boolean) {
  const ref = useRef<HTMLSpanElement>(null);
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    if (!enabled) {
      setVisible(false);
      return;
    }
    if (typeof IntersectionObserver === 'undefined') {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        setVisible(true);
        observer.disconnect();
      }
    });
    if (ref.current) observer.observe(ref.current);
    return () => observer.disconnect();
  }, [enabled]);

  return { ref, visible };
}

const LinkRowIcon = memo(function LinkRowIcon({
  rawHost,
  native,
  active,
  linkPreviewEnabled,
  faviconProvider,
}: {
  rawHost: string | null;
  native: boolean;
  active: boolean;
  linkPreviewEnabled: boolean;
  faviconProvider: FaviconProvider;
}) {
  const canonicalHost = useMemo(
    () => (rawHost ? canonicalFaviconHost(rawHost) : null),
    [rawHost],
  );
  const allowVisual = linkPreviewEnabled && faviconProvider !== 'none';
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
          <stop offset="0%" stopColor="#1684EE" />
          <stop offset="100%" stopColor="#0567D8" />
        </linearGradient>
        <linearGradient id={lightGrad} x1="9" y1="8" x2="22" y2="16" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#2FB5FA" />
          <stop offset="100%" stopColor="#1495EC" />
        </linearGradient>
        <linearGradient id={upperShade} x1="6.4" y1="8.5" x2="14.8" y2="12" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#033B86" stopOpacity="0" />
          <stop offset="28%" stopColor="#033B86" stopOpacity="0.42" />
          <stop offset="72%" stopColor="#033B86" stopOpacity="0.42" />
          <stop offset="100%" stopColor="#033B86" stopOpacity="0" />
        </linearGradient>
        <linearGradient id={lowerShade} x1="9.2" y1="12" x2="17.6" y2="15.5" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#044A9E" stopOpacity="0" />
          <stop offset="28%" stopColor="#044A9E" stopOpacity="0.38" />
          <stop offset="72%" stopColor="#044A9E" stopOpacity="0.38" />
          <stop offset="100%" stopColor="#044A9E" stopOpacity="0" />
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

function EmailRowIcon() {
  const id = useId();
  const clipId = `${id}-clip`;
  const bodyGrad = `${id}-body`;
  const shadeGrad = `${id}-shade`;
  const flapGrad = `${id}-flap`;
  return (
    <span className="clipboard-row-icon clipboard-row-icon-email" data-icon-kind="email" aria-hidden="true">
      <svg className="clipboard-email-svg" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <defs>
          <clipPath id={clipId}>
            <rect x="1.5" y="4" width="21" height="16" rx="2.4" />
          </clipPath>
          <linearGradient id={bodyGrad} x1="2" y1="5" x2="22" y2="20" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#26A9F7" />
            <stop offset="100%" stopColor="#128AE4" />
          </linearGradient>
          <linearGradient id={shadeGrad} x1="11.5" y1="12.5" x2="22.5" y2="19.5" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#0C76D6" stopOpacity="0.34" />
            <stop offset="100%" stopColor="#0962BF" stopOpacity="0.14" />
          </linearGradient>
          <linearGradient id={flapGrad} x1="12" y1="4" x2="12" y2="14.2" gradientUnits="userSpaceOnUse">
            <stop offset="0%" stopColor="#60ECFF" />
            <stop offset="100%" stopColor="#42DEFF" />
          </linearGradient>
        </defs>
        <g clipPath={`url(#${clipId})`}>
          <rect x="1.5" y="4" width="21" height="16" rx="2.4" fill={`url(#${bodyGrad})`} />
          <path d="M11.2 13.1 L22.5 5.8 V20 H21.6 Z" fill={`url(#${shadeGrad})`} />
          <path
            d="M1.5 6.3 L10.7 13.3 C11.48 13.9 12.52 13.9 13.3 13.3 L22.5 6.3"
            stroke="#064B98"
            strokeOpacity="0.22"
            strokeWidth="1.9"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          <path
            d="M1.5 4 H22.5 V5.8 L13.25 12.8 C12.5 13.38 11.5 13.38 10.75 12.8 L1.5 5.8 Z"
            fill={`url(#${flapGrad})`}
          />
        </g>
      </svg>
    </span>
  );
}

export const ClipboardRowTypeIcon = memo(function ClipboardRowTypeIcon({
  kind,
  match,
  textSubtype,
  native = false,
  active = true,
  linkPreviewEnabled = true,
  faviconProvider = 'direct',
}: {
  kind: 'text' | 'image' | 'files';
  match?: RecognizedText;
  textSubtype?: ClipboardTextSubtype;
  native?: boolean;
  active?: boolean;
  linkPreviewEnabled?: boolean;
  faviconProvider?: FaviconProvider;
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
    return (
      <LinkRowIcon
        rawHost={match?.kind === 'link' ? match.host : null}
        native={native}
        active={active}
        linkPreviewEnabled={linkPreviewEnabled}
        faviconProvider={faviconProvider}
      />
    );
  }

  if (match?.kind === 'email' || textSubtype === 'email') {
    return <EmailRowIcon />;
  }

  if (match?.kind === 'code') {
    return (
      <span className="clipboard-row-icon" data-icon-kind="code" aria-hidden="true">
        <Code2 className="clipboard-row-icon-svg" />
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
  textSubtype,
  native = false,
  active = true,
  linkPreviewEnabled = true,
  faviconProvider = 'direct',
  'data-tauri-drag-region': dragRegion,
}: {
  text: string;
  className: string;
  as?: 'span' | 'div';
  layout?: 'list' | 'detail';
  textSubtype?: ClipboardTextSubtype;
  native?: boolean;
  active?: boolean;
  linkPreviewEnabled?: boolean;
  faviconProvider?: FaviconProvider;
  'data-tauri-drag-region'?: string;
}) {
  const { leading, trimmed, trailing, match } = useMemo(() => recognizeClipboardText(text), [text]);
  const Tag = as;
  const effectiveKind = match.kind !== 'plain' ? match.kind : textSubtype;

  if (layout === 'list') {
    const content = match.kind === 'color'
      ? <>{collapseSingleLine(leading)}{trimmed}{collapseSingleLine(trailing)}</>
      : match.kind === 'link'
        ? <>
          {collapseSingleLine(leading)}
          {match.prefix && <span className="clipboard-link-muted">{match.prefix}</span>}
          <span className="clipboard-link-host">{match.host}</span>
          {match.rest && <span className="clipboard-link-rest">{match.rest}</span>}
          {collapseSingleLine(trailing)}
        </>
        : match.kind === 'email'
          ? <>
            {collapseSingleLine(leading)}
            <span className="clipboard-link-host">{match.local}</span>
            <span className="clipboard-link-muted">@</span>
            <span>{match.domain}</span>
            {collapseSingleLine(trailing)}
          </>
          : collapseSingleLine(text);

    return (
      <Tag className="clipboard-row-entry" data-content-kind={effectiveKind} data-tauri-drag-region={dragRegion}>
        <ClipboardRowTypeIcon
          kind="text"
          match={match}
          textSubtype={textSubtype}
          native={native}
          active={active}
          linkPreviewEnabled={linkPreviewEnabled}
          faviconProvider={faviconProvider}
        />
        <span className={`${className} clipboard-row-entry-text`} data-content-kind={effectiveKind}>
          {content}
        </span>
      </Tag>
    );
  }

  const kind = match.kind === 'plain' ? undefined : match.kind;

  if (match.kind === 'color') {
    return (
      <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
        {leading}
        <span
          className="clipboard-color-swatch"
          data-alpha={match.hasAlpha || undefined}
          style={{ '--swatch-color': match.cssColor } as CSSProperties}
          aria-hidden="true"
        />
        {trimmed}
        {trailing}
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
        <span className="clipboard-link-host">{match.local}</span>
        <span className="clipboard-link-muted">@</span>
        <span>{match.domain}</span>
        {trailing}
      </Tag>
    );
  }

  return (
    <Tag className={className} data-content-kind={kind} data-tauri-drag-region={dragRegion}>
      {text}
    </Tag>
  );
});
