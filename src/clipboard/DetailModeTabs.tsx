import { useRef } from 'react';
import type { MessageKey } from '../shared/i18n';
import { handleTablistKeyDown } from '../shared/tablist';
import { useMeasuredSlidingThumb } from '../shared/useSegmentedGlide';

export type ImageOcrErrorKind = 'failed' | 'limit' | 'missing' | 'denied';

export const IMAGE_OCR_ERROR_KEYS: Record<ImageOcrErrorKind, MessageKey> = {
  failed: 'clipboardImageOcrFailed',
  limit: 'clipboardImageOcrLimit',
  missing: 'clipboardFeedbackCopyFileMissing',
  denied: 'clipboardFeedbackCopyFileDenied',
};

export function classifyImageOcrError(error: unknown): ImageOcrErrorKind {
  const code = typeof error === 'string' ? error : (error instanceof Error ? error.message : '');
  switch (code) {
    case 'ocr_image_limit':
      return 'limit';
    case 'clipboard_file_missing':
    case 'clipboard_image_missing':
      return 'missing';
    case 'clipboard_file_denied':
      return 'denied';
    default:
      return 'failed';
  }
}

export function DetailModeTabs<T extends string>({
  ariaLabel,
  tabs,
  activeTab,
  labels,
  onSelect,
}: {
  ariaLabel: string;
  tabs: readonly T[];
  activeTab: T;
  labels: Record<T, string>;
  onSelect: (next: T) => void;
}) {
  const tablistRef = useRef<HTMLDivElement>(null);
  const measureKey = tabs.map((tabId) => `${tabId}:${labels[tabId]}`).join('|');
  const thumb = useMeasuredSlidingThumb(tablistRef, activeTab, measureKey);

  return (
    <div
      ref={tablistRef}
      className="clipboard-detail-mode"
      data-sliding={thumb.ready ? 'true' : undefined}
      data-animate={thumb.animate ? 'true' : undefined}
      role="tablist"
      aria-label={ariaLabel}
      aria-orientation="horizontal"
      data-tauri-drag-region="false"
      onKeyDown={(event) => handleTablistKeyDown(event, tabs, activeTab, onSelect)}
    >
      {thumb.ready && (
        <span
          className="clipboard-detail-mode-thumb"
          aria-hidden="true"
          style={{ transform: `translate3d(${thumb.left}px, 0, 0)`, width: `${thumb.width}px` }}
        >
          <span
            key={thumb.glide}
            className={thumb.glide > 0 ? 'clipboard-detail-mode-thumb-body is-gliding' : 'clipboard-detail-mode-thumb-body'}
          />
        </span>
      )}
      {tabs.map((tabId) => {
        const selected = tabId === activeTab;
        return (
          <button
            key={tabId}
            type="button"
            role="tab"
            data-tab={tabId}
            aria-selected={selected}
            tabIndex={selected ? 0 : -1}
            onClick={() => onSelect(tabId)}
          >
            {labels[tabId]}
          </button>
        );
      })}
    </div>
  );
}
