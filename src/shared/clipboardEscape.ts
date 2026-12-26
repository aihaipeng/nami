import { useEffect, useEffectEvent } from 'react';
import type { WindowState } from './contracts';
import { matchesBinding } from './shortcuts';

export function hasClipboardDetailMode(windowState: WindowState) {
  return Boolean(
    windowState.clipboardDetailVisible && windowState.clipboardDetailTranslate,
  );
}

export function useClipboardEscape({
  active,
  windowState,
  command,
  composing,
  localModalOpen = false,
  onLocalOverlayEscape,
  onBeforeHide,
}: {
  active: boolean;
  windowState: WindowState;
  command: (name: string, args?: Record<string, unknown>) => Promise<void>;
  composing?: () => boolean;
  localModalOpen?: boolean;
  onLocalOverlayEscape?: () => boolean;
  onBeforeHide?: () => void;
}) {
  const handleKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (!active || event.defaultPrevented || composing?.() || event.isComposing || event.keyCode === 229) return;
    if (!matchesBinding({ code: 'Escape', modifiers: [] }, event)) return;
    // Local modals in this WebView (including single-WebView detail modals) handle Escape themselves.
    if (localModalOpen || document.querySelector('dialog[open], .clipboard-editor-layer')) return;
    event.preventDefault();
    if (event.repeat) return;
    // Cross-WebView modal (Note editor / Delete confirm) owns Escape before anything underneath.
    if (windowState.recordsEditorOpen) {
      void command('records_editor_escape');
      return;
    }
    // Local transient overlay fallback (e.g. context menu when focus slipped to document.body).
    if (onLocalOverlayEscape?.()) return;
    // Active detail translate view exits back to normal detail preview first.
    if (hasClipboardDetailMode(windowState)) {
      void command('clipboard_detail_mode_exit');
      return;
    }
    onBeforeHide?.();
    void command('window_hide', { region: 'clipboard' });
  });

  useEffect(() => {
    if (!active) return;
    const listener = (event: KeyboardEvent) => handleKeyDown(event);
    window.addEventListener('keydown', listener);
    return () => window.removeEventListener('keydown', listener);
  }, [active]);
}
