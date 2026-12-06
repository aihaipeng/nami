import { useEffect, useState } from 'react';
import type { Translate } from '../shared/i18n';
import { useReducedMotion } from '../shared/useReducedMotion';
import { CLIPBOARD_FEEDBACK_META, type ClipboardFeedbackKind, type ClipboardFeedbackTone } from './clipboardFeedback';

const TOAST_VISIBLE_MS = 1200;
const TOAST_EXIT_MS = 160;

export interface ClipboardFeedbackNotice {
  kind: ClipboardFeedbackKind;
  seq: number;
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
}: {
  notice: ClipboardFeedbackNotice | null;
  t: Translate;
  onExpired: (seq: number) => void;
}) {
  const reducedMotion = useReducedMotion();
  const [exitingSeq, setExitingSeq] = useState<number | null>(null);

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
    }, TOAST_VISIBLE_MS);
    return () => {
      window.clearTimeout(hideTimer);
      if (exitTimer !== null) window.clearTimeout(exitTimer);
    };
  }, [notice?.seq, reducedMotion, onExpired]);

  const meta = notice ? CLIPBOARD_FEEDBACK_META[notice.kind] : null;
  const exiting = Boolean(notice && exitingSeq === notice.seq);

  return <div className="clipboard-feedback-host" aria-live="polite" aria-atomic="true">
    {notice && meta && <div
      key={notice.seq}
      className="clipboard-feedback-toast"
      data-tone={meta.tone}
      data-feedback-kind={notice.kind}
      data-exiting={exiting || undefined}
    >
      <FeedbackBadgeIcon tone={meta.tone} />
      <span className="clipboard-feedback-label">{t(meta.label)}</span>
    </div>}
  </div>;
}
