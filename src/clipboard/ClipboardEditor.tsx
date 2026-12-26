import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { X } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ActivityBeam } from '../shared/ActivityBeam';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import { focusDialogInitial, handleDialogActionArrows, isPlainDialogKey, trapDialogTab } from '../shared/dialogFocus';
import { translator, type Translate } from '../shared/i18n';
import { suppressHover } from '../shared/windowMoveGuard';
import { HistoryIcon } from '../translation/HistoryIcon';

const editorOutsideSwallower = createOutsideInteractionSwallower();

const fallbackTranslate = translator('en');

interface Detail { title: string; text: string; kind: 'text' | 'image' | 'files' }
export function ClipboardEditor({
  recordId,
  t = fallbackTranslate,
  onClose,
  onReturnFocus,
  onSaved,
  onDeleted,
  saveTitle,
  saveRecord,
  deleteRecord,
  confirmDelete = false,
  deleteDescription,
  portalTarget,
}: {
  recordId: string;
  t?: Translate;
  saveTitle?: (title: string) => Promise<boolean>;
  saveRecord?: (payload: { title: string; text?: string }) => Promise<void>;
  deleteRecord?: () => Promise<boolean>;
  confirmDelete?: boolean;
  deleteDescription?: string;
  onClose: () => void;
  onReturnFocus: (deleted?: boolean) => void;
  onSaved?: (detail: Detail) => void;
  onDeleted?: () => void;
  portalTarget?: Element | null;
}) {
  const [detail, setDetail] = useState<Detail | null>(null);
  const [title, setTitle] = useState('');
  const [text, setText] = useState('');
  const [error, setError] = useState(false);
  const [saving, setSaving] = useState(false);
  const [entered, setEntered] = useState(false);
  const [closing, setClosing] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [confirmMode, setConfirmMode] = useState<'navigation' | 'delete' | null>(null);
  const navigation = confirmMode !== null;
  const titleId = useId();
  const confirmation = useRef<HTMLDivElement>(null);
  const card = useRef<HTMLFormElement>(null);
  const titleInputRef = useRef<HTMLInputElement>(null);
  const mounted = useRef(true);
  const closingRef = useRef(false);
  const savingRef = useRef(false);
  const pendingNavigationRef = useRef(false);
  const returnToContentRef = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useLayoutEffect(() => {
    suppressHover();
    editorOutsideSwallower.clear();
    card.current?.getBoundingClientRect();
    const frame = requestAnimationFrame(() => setEntered(true));
    return () => {
      cancelAnimationFrame(frame);
      editorOutsideSwallower.clear();
      suppressHover();
    };
  }, []);
  useEffect(() => { card.current?.focus({ preventScroll: true }); }, []);
  useEffect(() => {
    let active = true;
    setError(false);
    void invoke<Detail>(
      saveTitle ? 'history_record_note' : 'clipboard_record_detail',
      { recordId },
    ).then((value) => {
      if (!active) return;
      setDetail(value); setTitle(value.title); setText(value.text);
    }).catch(() => { if (active) setError(true); });
    return () => { active = false; };
  }, [recordId, attempt, Boolean(saveTitle)]);
  useEffect(() => { if (detail) card.current?.querySelector('input')?.focus({ preventScroll: true }); }, [detail]);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; window.clearTimeout(timer.current); }; }, []);
  const dirty = detail !== null && (title !== detail.title || detail.kind === 'text' && text !== detail.text);
  const canEditText = detail !== null && detail.kind === 'text' && !saveTitle;
  const willDelete = canEditText && text.trim().length === 0;
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;
  useEffect(() => {
    void invoke('records_editor_set', { dirty, open: true }).catch(() => { if (mounted.current) setError(true); });
  }, [dirty]);
  const handleEscapeRef = useRef<() => void>(() => {});
  useEffect(() => {
    let disposed = false;
    const subscription = listen('records_navigation_requested', () => {
      if (disposed) return;
      if (closingRef.current) {
        void invoke('records_navigation_resolve', { proceed: true });
        return;
      }
      if (savingRef.current) {
        pendingNavigationRef.current = true;
        return;
      }
      if (dirtyRef.current) setConfirmMode('navigation');
      else void invoke('records_navigation_resolve', { proceed: true });
    });
    const escapeSubscription = listen('records_escape_requested', () => {
      if (!disposed) handleEscapeRef.current();
    });
    return () => {
      disposed = true;
      void subscription.then((remove) => remove()).catch(() => {});
      void escapeSubscription.then((remove) => remove()).catch(() => {});
      void invoke('records_editor_set', { dirty: false, open: false }).catch(() => {});
    };
  }, []);
  useEffect(() => {
    suppressHover();
    if (navigation && confirmation.current) {
      focusDialogInitial(confirmation.current);
      return;
    }
    const targetField = returnToContentRef.current ? 'textarea' : 'input';
    returnToContentRef.current = false;
    (card.current?.querySelector(targetField) ?? card.current?.querySelector('input'))?.focus({ preventScroll: true });
  }, [navigation]);
  function finishNavigation() {
    onClose();
    void invoke('records_navigation_resolve', { proceed: true });
  }
  function cancelNavigation() {
    const previousMode = confirmMode;
    returnToContentRef.current = previousMode === 'delete';
    setConfirmMode(null);
    setError(false);
    if (previousMode === 'navigation') void invoke('records_navigation_resolve', { proceed: false });
  }
  function startClose(navigate = false, deleted = false) {
    closingRef.current = true;
    setClosing(true);
    const shouldNavigate = navigate || pendingNavigationRef.current;
    pendingNavigationRef.current = false;
    timer.current = window.setTimeout(() => {
      void invoke('records_editor_set', { dirty: false, open: false }).catch(() => {});
      if (shouldNavigate) finishNavigation();
      else { onClose(); onReturnFocus(deleted); }
    }, window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 140);
  }
  function close(navigate = false) {
    if (savingRef.current || closingRef.current) return;
    startClose(navigate);
  }
  async function save(navigate = false, confirmedDelete = false) {
    if (!detail || savingRef.current || closingRef.current) return;
    if (willDelete) {
      if (confirmDelete && !confirmedDelete) {
        setError(false);
        setConfirmMode('delete');
        return;
      }
      savingRef.current = true;
      setSaving(true); setError(false);
      try {
        if (deleteRecord) {
          if (!await deleteRecord()) throw new Error('record_delete');
        } else {
          await invoke('clipboard_record_update', { recordId, action: 'delete' });
        }
        if (!mounted.current) return;
        dirtyRef.current = false;
        // Release the native navigation guard before the card stops intercepting clicks.
        await invoke('records_editor_set', { dirty: false, open: true });
        if (!mounted.current) return;
        onDeleted?.();
        startClose(navigate, true);
      } catch {
        if (mounted.current) {
          setError(true);
          if (pendingNavigationRef.current) {
            pendingNavigationRef.current = false;
            setConfirmMode('navigation');
          }
        }
      } finally {
        savingRef.current = false;
        if (mounted.current) setSaving(false);
      }
      return;
    }
    savingRef.current = true;
    setSaving(true); setError(false);
    try {
      if (saveTitle) { if (!await saveTitle(title)) throw new Error('note_save'); }
      else if (saveRecord) await saveRecord({ title, ...(detail.kind === 'text' ? { text } : {}) });
      else await invoke('clipboard_record_update', { recordId, action: 'edit', title, ...(detail.kind === 'text' ? { text } : {}) });
      if (!mounted.current) return;
      dirtyRef.current = false;
      // Release the native navigation guard before the card stops intercepting clicks.
      await invoke('records_editor_set', { dirty: false, open: true });
      if (!mounted.current) return;
      onSaved?.({ title, text, kind: detail.kind });
      startClose(navigate);
    } catch {
      if (mounted.current) {
        setError(true);
        if (pendingNavigationRef.current) {
          pendingNavigationRef.current = false;
          setConfirmMode('navigation');
        }
      }
    } finally {
      savingRef.current = false;
      if (mounted.current) setSaving(false);
    }
  }
  handleEscapeRef.current = () => {
    if (savingRef.current || closingRef.current) return;
    if (navigation) cancelNavigation();
    else close();
  };
  const handleKeyRef = useRef<(event: KeyboardEvent) => void>(() => {});
  handleKeyRef.current = (event: KeyboardEvent) => {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) handleEscapeRef.current();
      return;
    }
    if (navigation && confirmation.current && handleDialogActionArrows(event, confirmation.current)) return;
    if (!navigation && card.current && handleDialogActionArrows(event, card.current, '.clipboard-editor-actions button:not(:disabled)')) return;
    if (isPlainDialogKey(event, 'Enter')) {
      if (navigation) {
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat || savingRef.current || closingRef.current) return;
        const activeEl = document.activeElement;
        const action = activeEl instanceof HTMLButtonElement ? activeEl.dataset.confirmAction : undefined;
        if (action === 'cancel') cancelNavigation();
        else if (action === 'discard') close(confirmMode === 'navigation');
        else void save(confirmMode === 'navigation', true);
        return;
      }
      if (event.target instanceof HTMLButtonElement && event.target.type !== 'submit') return;
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) void save();
      return;
    }
    const scope = navigation ? confirmation.current : card.current;
    if (scope) trapDialogTab(event, scope);
  };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => handleKeyRef.current(event);
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, []);
  const nonEditable = detail !== null && detail.kind !== 'text';
  const isDeleteConfirm = confirmMode === 'delete' || willDelete;
  const confirmHeading = isDeleteConfirm ? t('clipboardDeleteMarkedTitle') : t('editorUnsavedHeading');
  const dedupedDeleteDescription = deleteDescription
    ? deleteDescription
      .replace(/^这条记录/, '')
      .replace(/^This record /, 'this record ')
    : undefined;
  const confirmMessage = confirmMode === 'delete'
    ? (deleteDescription ?? t('clipboardDeleteUnmarked'))
    : willDelete
      ? (confirmDelete && dedupedDeleteDescription
        ? t('editorEmptyDeleteWithDetail').replace('{detail}', dedupedDeleteDescription)
        : t('editorEmptyDeleteMessage'))
      : t('editorUnsavedMessage');
  const failedMessage = willDelete ? t('editorDeleteFailed') : t('editorSaveFailed');
  const target = portalTarget ?? document.body;
  const scoped = target !== document.body;
  return createPortal(<div className={`clipboard-editor-layer${scoped ? ' scoped' : ''}${entered && !closing ? ' open' : ''}${closing ? ' closing' : ''}`} onMouseDown={(event) => { if (event.target === event.currentTarget && navigation) event.preventDefault(); }} onPointerDown={(event) => {
    if (event.button !== 0 || event.target !== event.currentTarget || navigation || savingRef.current || closingRef.current) return;
    event.preventDefault();
    event.stopPropagation();
    editorOutsideSwallower.swallow(undefined, portalTarget ?? document.querySelector('.app-surface'));
    close();
  }}>
    <form ref={card} className="floating-panel clipboard-editor" role="dialog" aria-modal="true" aria-labelledby={titleId} tabIndex={-1}
      inert={navigation}
      onSubmit={(event) => { event.preventDefault(); if (!navigation) void save(); }}>
      <ActivityBeam label={t('working')} active={(!detail && !error) || (saving && !navigation)} />
      <strong id={titleId} className="bookmark-dialog-title clipboard-editor-title">
        <span className="bookmark-dialog-title-icon" data-symbol="note" aria-hidden="true">
          <HistoryIcon name="note" />
        </span>
        <span>{t('recordNote')}</span>
      </strong>
      <div aria-hidden={!detail || undefined} inert={!detail || navigation}>
        <label>
          <span className="clipboard-editor-label">{t('editorTitle')}</span>
          <span className="clipboard-editor-title-field">
            <input ref={titleInputRef} aria-label={t('editorTitle')} maxLength={200} value={title} onChange={(event) => setTitle(event.target.value)} disabled={!detail || saving || closing} />
            {title.length > 0 && detail !== null && !saving && !closing && (
              <button
                type="button"
                tabIndex={-1}
                className="clipboard-editor-title-clear"
                aria-label={t('clearTitle')}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => {
                  setTitle('');
                  titleInputRef.current?.focus({ preventScroll: true });
                }}
              >
                <X aria-hidden="true" />
              </button>
            )}
          </span>
        </label>
        {!nonEditable && (
          <label><span className="clipboard-editor-label">{t('editorContent')}</span><textarea aria-label={t('editorContent')} aria-description={!saveTitle ? t('editorNewlineHint') : undefined} value={text} readOnly={!!saveTitle || detail?.kind !== 'text'} onChange={(event) => { if (!saveTitle) setText(event.target.value); }} disabled={!detail || saving || closing} />{!saveTitle && <p className="clipboard-editor-hint">{t('editorNewlineHint')}</p>}</label>
        )}
      </div>
      {error && !navigation && <p role="alert" className="clipboard-editor-error">{detail ? failedMessage : t('editorLoadFailed')}{!detail && <button type="button" onClick={() => setAttempt((value) => value + 1)}>{t('retry')}</button>}</p>}
      <div className="clipboard-editor-actions" inert={navigation}>
        <button type="button" onClick={() => close()} disabled={saving || closing} aria-keyshortcuts="Escape">{t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span></button>
        <button type="submit" className={willDelete ? 'clipboard-editor-danger-action' : undefined} disabled={!detail || saving || closing} aria-keyshortcuts="Enter">{willDelete ? t('clipboardDeleteConfirm') : t('editorSave')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span></button>
      </div>
    </form>
    {navigation && <div
      className="clipboard-delete-confirm-layer clipboard-navigation-confirm-layer"
      onMouseDown={(event) => { if (event.target === event.currentTarget) event.preventDefault(); }}
      onPointerDown={(event) => {
        if (event.button !== 0 || event.target !== event.currentTarget || savingRef.current || closingRef.current) return;
        event.preventDefault();
        event.stopPropagation();
        editorOutsideSwallower.swallow(undefined, portalTarget ?? document.querySelector('.app-surface'));
        cancelNavigation();
      }}
    >
      <div ref={confirmation} tabIndex={-1} className="clipboard-delete-confirm clipboard-navigation-confirm" role="alertdialog" aria-modal="true" aria-label={confirmHeading}>
        <ActivityBeam label={t('working')} active={saving} />
        <strong className="bookmark-dialog-title">
          <span
            className={`bookmark-dialog-title-icon${isDeleteConfirm ? ' clipboard-dialog-title-danger' : ''}`}
            data-symbol={isDeleteConfirm ? 'trash' : 'note'}
            aria-hidden="true"
          >
            <HistoryIcon name={isDeleteConfirm ? 'trash' : 'note'} />
          </span>
          <span>{confirmHeading}</span>
        </strong>
        <p>{confirmMessage}</p>
        {error && <p role="alert" className="clipboard-editor-error">{failedMessage}</p>}
        <div className="clipboard-delete-confirm-actions">
          <button type="button" data-confirm-action="cancel" aria-keyshortcuts="Escape" disabled={saving || closing} onClick={cancelNavigation}>{t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span></button>
          {confirmMode !== 'delete' && <button type="button" data-confirm-action="discard" disabled={saving || closing} onClick={() => close(confirmMode === 'navigation')}>{t('editorDiscard')}</button>}
          <button type="button" data-initial-focus data-confirm-action="save" className={isDeleteConfirm ? 'clipboard-delete-confirm-action clipboard-editor-danger-action' : undefined} aria-keyshortcuts="Enter" disabled={saving || closing} onClick={() => void save(confirmMode === 'navigation', true)}>{isDeleteConfirm ? t('clipboardDeleteConfirm') : t('editorSave')}<span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span></button>
        </div>
      </div>
    </div>}
  </div>, target);
}
