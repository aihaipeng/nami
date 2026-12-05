import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Bookmark, Check } from 'lucide-react';
import {
  BOOKMARK_COLORS,
  bookmarkCheckVar,
  bookmarkColorVar,
  nextDefaultBookmarkColor,
  nextDefaultBookmarkName,
  normalizeBookmarkColorId,
  sanitizeBookmarkNameInput,
  validateBookmarkName,
  type BookmarkColorId,
  type BookmarkGroup,
} from '../shared/bookmarks';
import { createOutsideInteractionSwallower } from '../shared/FloatingPanel';
import type { Translate } from '../shared/i18n';

const groupDialogOutsideSwallower = createOutsideInteractionSwallower();

export function BookmarkGroupDialog({
  mode,
  initialGroup,
  groups,
  native = false,
  portalTarget,
  t,
  onCancel,
  onSaved,
}: {
  mode: 'create' | 'edit';
  initialGroup?: BookmarkGroup;
  groups: readonly BookmarkGroup[];
  native?: boolean;
  portalTarget?: Element | null;
  t: Translate;
  onCancel: () => void;
  onSaved?: (group: BookmarkGroup) => void;
}) {
  const [name, setName] = useState(() =>
    mode === 'edit' && initialGroup
      ? initialGroup.name
      : nextDefaultBookmarkName(groups, t('bookmarkDefaultPrefix')),
  );
  const [color, setColor] = useState<BookmarkColorId>(() =>
    mode === 'edit' && initialGroup
      ? normalizeBookmarkColorId(initialGroup.color)
      : nextDefaultBookmarkColor(groups),
  );
  const [serverError, setServerError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const dialog = useRef<HTMLDialogElement>(null);
  const scopedBox = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const titleId = useId();
  const inputId = useId();
  const errorId = useId();
  const mounted = useRef(true);
  const savingRef = useRef(false);
  const cancelRef = useRef(onCancel);
  cancelRef.current = onCancel;
  const scoped = Boolean(portalTarget);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    void invoke('records_editor_set', { dirty: false, open: true }).catch(() => {});
    const escapeSubscription = listen('records_escape_requested', () => {
      if (!disposed && !savingRef.current) cancelRef.current();
    });
    return () => {
      disposed = true;
      void escapeSubscription.then((remove) => remove()).catch(() => {});
      void invoke('records_editor_set', { dirty: false, open: false }).catch(() => {});
    };
  }, [native]);

  useLayoutEffect(() => {
    const element = scoped ? scopedBox.current : dialog.current;
    if (!element) return;
    groupDialogOutsideSwallower.clear();
    const trigger = document.activeElement;
    if (!scoped && element instanceof HTMLDialogElement) element.showModal();
    inputRef.current?.focus({ preventScroll: true });
    inputRef.current?.select();

    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Tab') {
        const focusables = [...element.querySelectorAll<HTMLElement>('button:not(:disabled):not([tabindex="-1"]), input:not(:disabled), [tabindex="0"]')];
        if (focusables.length > 0) {
          const first = focusables[0];
          const last = focusables[focusables.length - 1];
          const activeEl = document.activeElement;
          if (event.shiftKey) {
            if (activeEl === first || activeEl === element || !element.contains(activeEl)) {
              event.preventDefault();
              last.focus({ preventScroll: true });
            }
          } else if (activeEl === last || !element.contains(activeEl)) {
            event.preventDefault();
            first.focus({ preventScroll: true });
          }
        } else {
          event.preventDefault();
        }
        return;
      }
      if (event.key !== 'Escape') return;
      const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat || modified || savingRef.current) return;
      cancelRef.current();
    };
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('keydown', onKey, true);
      if (!scoped && element instanceof HTMLDialogElement) element.close();
      if (trigger instanceof HTMLElement && trigger.isConnected && !trigger.closest('[inert]')) trigger.focus({ preventScroll: true });
    };
  }, [scoped]);

  const excludeId = mode === 'edit' ? initialGroup?.id : undefined;
  const localError = validateBookmarkName(name, groups, excludeId);
  const errorText = localError === 'empty'
    ? t('bookmarkNameEmptyError')
    : localError === 'tooLong'
      ? t('bookmarkNameTooLongError')
      : localError === 'duplicate'
        ? t('bookmarkNameDuplicateError')
        : serverError;

  async function handleSubmit() {
    if (savingRef.current || localError !== null) return;
    if (!native) {
      const now = Date.now();
      const synthetic: BookmarkGroup = mode === 'edit' && initialGroup
        ? { ...initialGroup, name: name.trim(), color }
        : { id: `bookmark-${now}`, name: name.trim(), color, position: groups.length, createdAt: now };
      onSaved?.(synthetic);
      return;
    }
    savingRef.current = true;
    setSaving(true);
    setServerError(null);
    try {
      const saved = mode === 'edit' && initialGroup
        ? await invoke<BookmarkGroup>('bookmark_group_update', { id: initialGroup.id, name: name.trim(), color })
        : await invoke<BookmarkGroup>('bookmark_group_create', { name: name.trim(), color });
      if (!mounted.current) return;
      onSaved?.(saved);
    } catch (reason) {
      if (!mounted.current) return;
      const code = reason instanceof Error ? reason.message : String(reason);
      if (code === 'bookmark_name_duplicate') setServerError(t('bookmarkNameDuplicateError'));
      else if (code === 'bookmark_name_empty') setServerError(t('bookmarkNameEmptyError'));
      else if (code === 'bookmark_limit_reached') setServerError(t('bookmarkLimitReachedError'));
      else setServerError(t('bookmarkSaveFailedError'));
    } finally {
      if (mounted.current) {
        savingRef.current = false;
        setSaving(false);
      }
    }
  }

  function dismissFromBackdrop(event: ReactPointerEvent) {
    event.preventDefault();
    event.stopPropagation();
    groupDialogOutsideSwallower.swallow(undefined, portalTarget ?? document.querySelector('.app-surface'));
    if (!savingRef.current) cancelRef.current();
  }

  const formContent = <form
    noValidate
    onSubmit={(event) => {
      event.preventDefault();
      void handleSubmit();
    }}
  >
        <strong id={titleId} className="bookmark-dialog-title">
          <span className="bookmark-dialog-title-icon" data-symbol="bookmark" aria-hidden="true">
            <Bookmark className="bookmark-dialog-title-svg" strokeWidth={2.1} aria-hidden="true" />
          </span>
          <span>{t(mode === 'edit' ? 'editBookmark' : 'addBookmark')}</span>
        </strong>
        <div className="bookmark-dialog-fields">
          <label htmlFor={inputId} className="bookmark-dialog-label">{t('bookmarkNameLabel')}</label>
          <div className="bookmark-dialog-control">
            <input
              id={inputId}
              ref={inputRef}
              type="text"
              value={name}
              placeholder={t('bookmarkNamePlaceholder')}
              aria-invalid={Boolean(errorText) || undefined}
              aria-describedby={errorText ? errorId : undefined}
              disabled={saving}
              onChange={(event) => {
                setName(sanitizeBookmarkNameInput(event.target.value));
                if (serverError) setServerError(null);
              }}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                if (event.key === 'Enter') {
                  event.preventDefault();
                  void handleSubmit();
                }
              }}
            />
            {errorText && <p id={errorId} className="bookmark-dialog-error" role="alert">{errorText}</p>}
          </div>
          <span id={`${titleId}-colors`} className="bookmark-dialog-label bookmark-dialog-color-label">{t('bookmarkColorLabel')}</span>
          <div
            className="bookmark-swatch-grid"
            role="radiogroup"
            aria-labelledby={`${titleId}-colors`}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              if (event.key === 'Enter' && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
                event.preventDefault();
                event.stopPropagation();
                if (!event.repeat) void handleSubmit();
                return;
              }
              const currentIndex = BOOKMARK_COLORS.findIndex((item) => item.id === color);
              let nextIndex = -1;
              if (event.key === 'ArrowRight') nextIndex = (currentIndex + 1) % BOOKMARK_COLORS.length;
              else if (event.key === 'ArrowLeft') nextIndex = (currentIndex - 1 + BOOKMARK_COLORS.length) % BOOKMARK_COLORS.length;
              else if (event.key === 'ArrowDown') nextIndex = (currentIndex + 5) % BOOKMARK_COLORS.length;
              else if (event.key === 'ArrowUp') nextIndex = (currentIndex - 5 + BOOKMARK_COLORS.length) % BOOKMARK_COLORS.length;
              if (nextIndex < 0) return;
              event.preventDefault();
              event.stopPropagation();
              const next = BOOKMARK_COLORS[nextIndex];
              if (!next) return;
              setColor(next.id);
              event.currentTarget.querySelectorAll<HTMLButtonElement>('button[role=radio]')[nextIndex]?.focus({ preventScroll: true });
            }}
          >
            {BOOKMARK_COLORS.map((option) => {
              const selected = option.id === color;
              return <button
                key={option.id}
                type="button"
                role="radio"
                aria-checked={selected}
                aria-label={t(option.labelKey)}
                data-color={option.id}
                tabIndex={selected ? 0 : -1}
                disabled={saving}
                className="bookmark-swatch-button"
                style={{
                  '--swatch-color': bookmarkColorVar(option.id),
                  '--swatch-check': bookmarkCheckVar(option.id),
                } as CSSProperties}
                onClick={() => setColor(option.id)}
              >
                {selected && <Check className="bookmark-swatch-check" aria-hidden="true" />}
              </button>;
            })}
          </div>
          <div className="clipboard-delete-confirm-actions bookmark-dialog-actions">
            <button type="button" disabled={saving} aria-keyshortcuts="Escape" onClick={onCancel}>
              {t('clipboardCancel')}
              <span className="keycaps" aria-hidden="true"><kbd>Esc</kbd></span>
            </button>
            <button
              type="submit"
              disabled={saving || localError !== null}
              aria-keyshortcuts="Enter"
              className="bookmark-dialog-primary"
            >
              {t(mode === 'edit' ? 'bookmarkSaveConfirm' : 'bookmarkCreateConfirm')}
              <span className="keycaps" aria-hidden="true"><kbd data-single="true">↵</kbd></span>
            </button>
          </div>
        </div>
      </form>;

  if (scoped && portalTarget) {
    return createPortal(
      <div
        className="clipboard-delete-confirm-layer"
        onPointerDown={(event) => {
          if (event.button !== 0 || event.target !== event.currentTarget) return;
          dismissFromBackdrop(event);
        }}
      >
        <div ref={scopedBox} tabIndex={-1} className="clipboard-delete-confirm bookmark-dialog bookmark-group-dialog" role="dialog" aria-modal="true" aria-labelledby={titleId}>
          {formContent}
        </div>
      </div>,
      portalTarget,
    );
  }

  return createPortal(
    <dialog
      ref={dialog}
      tabIndex={-1}
      className="clipboard-delete-confirm bookmark-dialog bookmark-group-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
      onPointerDown={(event) => {
        if (event.button !== 0 || event.target !== event.currentTarget) return;
        const rect = event.currentTarget.getBoundingClientRect();
        if (rect.width > 0 && (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom)) {
          dismissFromBackdrop(event);
        }
      }}
      onCancel={(event) => { event.preventDefault(); if (!savingRef.current) cancelRef.current(); }}
    >
      {formContent}
    </dialog>,
    document.body,
  );
}
