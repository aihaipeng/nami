import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ActivityBeam } from '../shared/ActivityBeam';
import { translator, type Translate } from '../shared/i18n';

const fallbackTranslate = translator('en');

interface Detail { title: string; text: string; kind: 'text' | 'image' | 'files' }
export function ClipboardEditor({ recordId, t = fallbackTranslate, onClose, onReturnFocus, onSaved, saveTitle, saveRecord, portalTarget }: { recordId: string; t?: Translate; saveTitle?: (title: string) => Promise<boolean>; saveRecord?: (payload: { title: string; text?: string }) => Promise<void>; onClose: () => void; onReturnFocus: () => void; onSaved?: (detail: Detail) => void; portalTarget?: Element | null }) {
  const [detail, setDetail] = useState<Detail | null>(null);
  const [title, setTitle] = useState('');
  const [text, setText] = useState('');
  const [error, setError] = useState(false);
  const [saving, setSaving] = useState(false);
  const [entered, setEntered] = useState(false);
  const [closing, setClosing] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [confirmMode, setConfirmMode] = useState<'local' | 'navigation' | null>(null);
  const navigation = confirmMode !== null;
  const confirmation = useRef<HTMLDivElement>(null);
  const card = useRef<HTMLFormElement>(null);
  const mounted = useRef(true);
  const closingRef = useRef(false);
  const savingRef = useRef(false);
  const pendingNavigationRef = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useLayoutEffect(() => {
    card.current?.getBoundingClientRect();
    const frame = requestAnimationFrame(() => setEntered(true));
    return () => cancelAnimationFrame(frame);
  }, []);
  useEffect(() => { card.current?.focus({ preventScroll: true }); }, []);
  useEffect(() => {
    let active = true;
    setError(false);
    void invoke<Detail>(saveTitle ? 'history_record_note' : 'clipboard_record_detail', { recordId }).then((value) => {
      if (!active) return;
      setDetail(value); setTitle(value.title); setText(value.text);
    }).catch(() => { if (active) setError(true); });
    return () => { active = false; };
  }, [recordId, attempt, Boolean(saveTitle)]);
  useEffect(() => { if (detail) card.current?.querySelector('input')?.focus({ preventScroll: true }); }, [detail]);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; window.clearTimeout(timer.current); }; }, []);
  const dirty = detail !== null && (title !== detail.title || detail.kind === 'text' && text !== detail.text);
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
  useEffect(() => { (navigation ? confirmation.current?.querySelector('button') : card.current?.querySelector('input'))?.focus({ preventScroll: true }); }, [navigation]);
  function finishNavigation() {
    onClose();
    void invoke('records_navigation_resolve', { proceed: true });
  }
  function cancelNavigation() {
    const resolveNavigation = confirmMode === 'navigation';
    setConfirmMode(null);
    if (resolveNavigation) void invoke('records_navigation_resolve', { proceed: false });
    card.current?.querySelector('input')?.focus({ preventScroll: true });
  }
  function close(navigate = false) {
    if (savingRef.current || closingRef.current) return;
    closingRef.current = true;
    setClosing(true);
    const shouldNavigate = navigate || pendingNavigationRef.current;
    pendingNavigationRef.current = false;
    timer.current = window.setTimeout(() => {
      void invoke('records_editor_set', { dirty: false, open: false }).catch(() => {});
      if (shouldNavigate) finishNavigation();
      else { onClose(); onReturnFocus(); }
    }, window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 140);
  }
  async function save(navigate = false) {
    if (!detail || savingRef.current || closingRef.current) return;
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
      closingRef.current = true;
      setClosing(true);
      const shouldNavigate = navigate || pendingNavigationRef.current;
      pendingNavigationRef.current = false;
      timer.current = window.setTimeout(() => {
        void invoke('records_editor_set', { dirty: false, open: false }).catch(() => {});
        if (shouldNavigate) finishNavigation();
        else { onClose(); onReturnFocus(); }
      }, window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 140);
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
    else if (dirtyRef.current) setConfirmMode('local');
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
    if (event.key === 'Enter' && !navigation && !event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey) {
      if (event.target instanceof HTMLButtonElement && event.target.type !== 'submit') return;
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) void save();
      return;
    }
    if (event.key === 'Tab') {
      const scope = navigation ? confirmation.current : card.current;
      if (!scope) return;
      const controls = [...scope.querySelectorAll<HTMLElement>('input:not(:disabled),textarea:not(:disabled),button:not(:disabled)')];
      if (!controls.length) { event.preventDefault(); return; }
      const first = controls[0], last = controls.at(-1);
      const activeEl = document.activeElement;
      if (event.shiftKey) {
        if (activeEl === first || activeEl === card.current || !scope.contains(activeEl)) {
          event.preventDefault();
          last?.focus({ preventScroll: true });
        }
      } else if (activeEl === last || !scope.contains(activeEl)) {
        event.preventDefault();
        first?.focus({ preventScroll: true });
      }
    }
  };
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => handleKeyRef.current(event);
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, []);
  const nonEditable = detail !== null && detail.kind !== 'text';
  const content = nonEditable ? t('editorNonEditable') : text;
  const target = portalTarget ?? document.body;
  const scoped = target !== document.body;
  return createPortal(<div className={`clipboard-editor-layer${scoped ? ' scoped' : ''}${entered && !closing ? ' open' : ''}${closing ? ' closing' : ''}`} onMouseDown={(event) => { if (event.target === event.currentTarget && (navigation || dirtyRef.current)) event.preventDefault(); }} onPointerDown={(event) => {
    if (event.button !== 0 || event.target !== event.currentTarget || navigation || savingRef.current || closingRef.current) return;
    event.preventDefault();
    event.stopPropagation();
    if (dirtyRef.current) setConfirmMode('local');
    else close();
  }}>
    <form ref={card} className="floating-panel clipboard-editor" role="dialog" aria-modal="true" aria-label={t('recordNote')} tabIndex={-1}
      onSubmit={(event) => { event.preventDefault(); if (!navigation) void save(); }}>
      <ActivityBeam label={t('working')} active={!detail && !error || saving} />
      <div aria-hidden={!detail || undefined} inert={!detail || navigation}>
        <label><span className="clipboard-editor-label">{t('editorTitle')}</span><input aria-label={t('editorTitle')} maxLength={200} value={title} onChange={(event) => setTitle(event.target.value)} disabled={!detail || saving || closing} /></label>
        <label><span className="clipboard-editor-label">{t('editorContent')}</span><textarea className={nonEditable ? 'non-editable' : undefined} aria-label={t('editorContent')} aria-description={!nonEditable && !saveTitle ? t('editorNewlineHint') : undefined} value={content} readOnly={!!saveTitle || detail?.kind !== 'text'} onChange={(event) => { if (!nonEditable && !saveTitle) setText(event.target.value); }} disabled={nonEditable || !detail || saving || closing} /></label>
      </div>
      {error && !navigation && <p role="alert" className="clipboard-editor-error">{detail ? t('editorSaveFailed') : t('editorLoadFailed')}{!detail && <button type="button" onClick={() => setAttempt((value) => value + 1)}>{t('retry')}</button>}</p>}
      <div className="clipboard-editor-actions" inert={navigation}><button type="button" onClick={() => close()} disabled={saving || closing} aria-keyshortcuts="Escape">{t('clipboardCancel')}<span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span></button><button type="submit" disabled={!detail || saving || closing} aria-keyshortcuts="Enter">{t('editorSave')}<span className="keycaps" aria-hidden="true"><kbd>↵</kbd></span></button></div>
      {navigation && <div ref={confirmation} className="clipboard-navigation-confirm" role="alertdialog" aria-modal="true" aria-label={t('editorUnsavedHeading')}>
        <strong>{t('editorUnsavedHeading')}</strong><p>{t('editorUnsavedMessage')}</p>{error && <p role="alert" className="clipboard-editor-error">{t('editorSaveFailed')}</p>}
        <div className="clipboard-editor-actions"><button type="button" disabled={saving || closing} onClick={cancelNavigation}>{t('clipboardCancel')}</button><button type="button" disabled={saving || closing} onClick={() => close(confirmMode === 'navigation')}>{t('editorDiscard')}</button><button type="button" disabled={saving || closing} onClick={() => void save(confirmMode === 'navigation')}>{t('editorSave')}</button></div>
      </div>}
    </form>
  </div>, target);
}
