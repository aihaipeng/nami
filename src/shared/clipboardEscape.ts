import { useEffect, useEffectEvent } from 'react';
import type { WindowState } from './contracts';
import { matchesBinding } from './shortcuts';

export function hasClipboardDetailMode(windowState: WindowState, localQr = false) {
  return Boolean(
    windowState.clipboardDetailVisible
    && (windowState.clipboardDetailTranslate
      || windowState.clipboardDetailOcr
      || windowState.clipboardDetailQr
      || localQr),
  );
}

export function useClipboardEscape({
  active,
  windowState,
  command,
  composing,
  localModalOpen = false,
  localQr = false,
  onLocalOverlayEscape,
  onLocalDetailModeExit,
  onBeforeHide,
}: {
  active: boolean;
  windowState: WindowState;
  command: (name: string, args?: Record<string, unknown>) => Promise<void>;
  composing?: () => boolean;
  localModalOpen?: boolean;
  localQr?: boolean;
  onLocalOverlayEscape?: () => boolean;
  onLocalDetailModeExit?: () => void;
  onBeforeHide?: () => void;
}) {
  const handleKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (!active || event.defaultPrevented || composing?.() || event.isComposing || event.keyCode === 229) return;
    if (!matchesBinding({ code: 'Escape', modifiers: [] }, event)) return;
    // Local modals in this WebView handle Escape via their capture-phase listeners.
    if (localModalOpen) return;
    event.preventDefault();
    if (event.repeat) return;
    // Cross-WebView modal (Note editor / Delete confirm) owns Escape before anything underneath.
    if (windowState.recordsEditorOpen) {
      void command('records_editor_escape');
      return;
    }
    // Local transient overlay fallback (e.g. context menu when focus slipped to document.body).
    if (onLocalOverlayEscape?.()) return;
    // Active detail sub-modes (Translate / OCR / QR) exit back to normal detail preview first.
    if (hasClipboardDetailMode(windowState, localQr)) {
      onLocalDetailModeExit?.();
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
