import { useEffect, useState } from 'react';
import type { Translate } from '../shared/i18n';
import { useReducedMotion } from '../shared/useReducedMotion';
import { CLIPBOARD_FEEDBACK_META, type ClipboardFeedbackKind, type ClipboardFeedbackTone } from './clipboardFeedback';

const SUCCESS_VISIBLE_MS = 1250;
const ERROR_VISIBLE_MS = 2500;
const TOAST_EXIT_MS = 160;

export interface ClipboardFeedbackNotice {
  kind: ClipboardFeedbackKind;
  seq: number;
  refreshSeq?: number;
}

function FeedbackBadgeIcon({ tone }: { tone: ClipboardFeedbackTone }) {
  return <span className="clipboard-feedback-icon" data-tone={tone} aria-hidden="true">
    <svg viewBox="0 0 16 16" fill="none">
      {tone === 'success'
        ? <path d="M4.5 8.2L6.9 10.6L11.6 5.6" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round" />
        : <path d="M5.2 5.2L10.8 10.8M10.8 5.2L5.2 10.8" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" />}
    </svg>
  </span>;
}

export function ClipboardFeedbackToast({
  notice,
  t,
  onExpired,
  accessibilityPermission = true,
}: {
  notice: ClipboardFeedbackNotice | null;
  t: Translate;
  onExpired: (seq: number) => void;
  accessibilityPermission?: boolean;
}) {
  const reducedMotion = useReducedMotion();
  const [exitingSeq, setExitingSeq] = useState<number | null>(null);

  const meta = notice ? CLIPBOARD_FEEDBACK_META[notice.kind] : null;
  const visibleMs = meta?.tone === 'error' ? ERROR_VISIBLE_MS : SUCCESS_VISIBLE_MS;
  const exiting = Boolean(notice && exitingSeq === notice.seq);

  useEffect(() => {
    if (!notice) {
      setExitingSeq(null);
      return;
    }
    setExitingSeq(null);
    const seq = notice.seq;
    let exitTimer: number | null = null;
    const hideTimer = window.setTimeout(() => {
      if (reducedMotion) {
        onExpired(seq);
        return;
      }
      setExitingSeq(seq);
      exitTimer = window.setTimeout(() => {
        onExpired(seq);
      }, TOAST_EXIT_MS);
    }, visibleMs);
    return () => {
      window.clearTimeout(hideTimer);
      if (exitTimer !== null) window.clearTimeout(exitTimer);
    };
  }, [notice?.seq, notice?.refreshSeq, visibleMs, reducedMotion, onExpired]);

  const isError = meta?.tone === 'error';
  // Cross-platform: macOS reports missing Accessibility permission while Windows
  // reports UIPI elevation blocks under the shared `permission_required` code.
  const labelKey = notice?.kind === 'pastePermissionRequired' && !accessibilityPermission
    ? 'clipboardFeedbackPasteBlockedByAdmin'
    : meta?.label;

  return <div className="clipboard-feedback-host" aria-live={isError ? 'assertive' : 'polite'} aria-atomic="true">
    {notice && meta && labelKey && <div
      key={notice.seq}
      className="clipboard-feedback-toast"
      data-tone={meta.tone}
      data-feedback-kind={notice.kind}
      data-exiting={exiting || undefined}
    >
      <FeedbackBadgeIcon tone={meta.tone} />
      <span className="clipboard-feedback-label">{t(labelKey)}</span>
    </div>}
  </div>;
}
