import { useEffect, useEffectEvent, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { translationShortcutEnabled, type AppSnapshot } from './contracts';
import {
  clipboardCategoryArrowDirection,
  clipboardGlobalBindings,
  clipboardKeyAction,
  clipboardPanelShortcuts,
  clipboardShortcutAvailable,
  isClipboardTranslateLaunchKey,
} from './clipboardShortcuts';
import { editsText, matchesBinding, recordWindowActions, sameBinding, shortcutActions } from './shortcuts';

const BLOCKING_OVERLAY_SELECTOR = '.clipboard-editor-layer, .clipboard-context-menu, .history-shortcuts-panel, .clipboard-navigation-confirm, .clipboard-delete-confirm';
const EXCLUDED_CONTAINERS = '.translation-panel, .preview-bar';
export const CLIPBOARD_DETAIL_ACTION_EVENT = 'nami:clipboard-detail-action';

export interface ForwardedClipboardKey {
  eventType: 'keydown' | 'keyup';
  key: string;
  code: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  repeat: boolean;
  focusClipboard: boolean;
}

export interface ClipboardRightKeyDecision {
  focusClipboard: boolean;
  repeatable: boolean;
  localAction?: 'note' | 'delete';
}

function isQuickPasteModifier(event: KeyboardEvent) {
  return event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.isComposing && event.keyCode !== 229;
}

function isInTranslatePane(target: EventTarget | null, snapshot: AppSnapshot) {
  if (target instanceof Element && target.closest('.clipboard-translate-slot')) return true;
  return !snapshot.window.clipboardDetailVisible && snapshot.window.clipboardTranslationVisible;
}

function isBlockedTarget(target: EventTarget | null, nativeHistory: boolean) {
  if (document.querySelector(BLOCKING_OVERLAY_SELECTOR)) return true;
  if (target instanceof Element) {
    if (target.closest('input, textarea, [contenteditable=true], [role=dialog], [role=menu], [role=listbox]')) return true;
    if (target.closest(EXCLUDED_CONTAINERS)) return true;
    if (!nativeHistory && !target.closest('.clipboard-right-panes')) return true;
    return false;
  }
  if (!nativeHistory) return true;
  return !(target === document.body || target === document.documentElement || target === document || target === window);
}

export function classifyClipboardRightKey(
  event: KeyboardEvent,
  snapshot: AppSnapshot,
  native: boolean,
): ClipboardRightKeyDecision | null {
  if (event.defaultPrevented || event.isComposing || event.keyCode === 229 || event.key === 'Dead') return null;
  if (!snapshot.window.clipboardVisible
    || (!snapshot.window.clipboardDetailVisible && !snapshot.window.clipboardTranslationVisible)
    || snapshot.window.standaloneTranslationVisible
    || snapshot.window.recordsEditorOpen) return null;
  if (isBlockedTarget(event.target, snapshot.capabilities.nativeHistory)) return null;

  const target = event.target;
  const inTranslatePane = isInTranslatePane(target, snapshot);
  if (target instanceof Element) {
    if (target.closest('.clipboard-pane-divider') && ['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return null;
    if (target.closest('[role=scrollbar]') && ['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End'].includes(event.key)) return null;
  }

  const plain = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
  if (plain && event.key === 'Escape') return null;

  const shortcuts = clipboardPanelShortcuts(snapshot);
  const localAvailable = shortcuts.filter(({ action, enabled, globalConflict, binding }) =>
    Boolean(binding && enabled && !globalConflict && clipboardShortcutAvailable(snapshot, native, action)));
  const preferences = snapshot.translationPreferences;

  for (const windowAction of recordWindowActions) {
    if (windowAction === 'openSettings') continue;
    const binding = preferences.shortcuts[windowAction];
    if (!binding || !translationShortcutEnabled(preferences, windowAction)) continue;
    if (localAvailable.some((local) => local.binding && sameBinding(local.binding, binding))) continue;
    if (matchesBinding(binding, event)) {
      return { focusClipboard: windowAction !== 'pin', repeatable: false };
    }
  }

  const action = clipboardKeyAction(shortcuts, event);
  if (action === 'preview') return null;
  const globalBinding = clipboardGlobalBindings(snapshot).some((binding) => matchesBinding(binding, event));
  if (!action && globalBinding) return null;

  const quickPaste = native && snapshot.capabilities.platform === 'macos' && snapshot.capabilities.autoPaste && !snapshot.storageError;
  if (!inTranslatePane && quickPaste && isQuickPasteModifier(event)) {
    if (/^Digit([1-5])$/.test(event.code)) {
      return { focusClipboard: false, repeatable: false };
    }
    if (/^Key([BEGHIJLMQRUY])$/.test(event.code)) {
      const letterTaken = editsText(event)
        || Boolean(action)
        || globalBinding
        || shortcutActions.some((name) => translationShortcutEnabled(preferences, name) && matchesBinding(preferences.shortcuts[name], event));
      if (!letterTaken) {
        return { focusClipboard: false, repeatable: false };
      }
    }
  }

  if (clipboardCategoryArrowDirection(shortcuts, snapshot, event, null) !== 0) {
    return { focusClipboard: true, repeatable: false };
  }

  if (plain && !action && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
    return { focusClipboard: true, repeatable: true };
  }

  if (plain && !action && event.key === 'Enter') {
    if (target instanceof HTMLButtonElement || target instanceof HTMLAnchorElement) return null;
    return { focusClipboard: false, repeatable: false };
  }

  if (action && clipboardShortcutAvailable(snapshot, native, action)) {
    const localAction = !inTranslatePane && snapshot.window.clipboardDetailVisible && (action === 'note' || action === 'delete')
      ? action
      : undefined;
    return {
      focusClipboard: action === 'note' || action === 'delete',
      repeatable: false,
      ...(localAction ? { localAction } : {}),
    };
  }

  return null;
}

export function dispatchForwardedClipboardKey(payload: ForwardedClipboardKey, searchInput?: HTMLInputElement | null) {
  if (payload.focusClipboard && searchInput && document.activeElement === searchInput) {
    searchInput.blur();
  }
  document.body.dispatchEvent(new KeyboardEvent(payload.eventType, {
    key: payload.key,
    code: payload.code,
    metaKey: payload.metaKey,
    ctrlKey: payload.ctrlKey,
    altKey: payload.altKey,
    shiftKey: payload.shiftKey,
    repeat: payload.repeat,
    bubbles: true,
    cancelable: true,
  }));
}

export function useClipboardRightKeyBridge({
  active,
  snapshot,
  native,
}: {
  active: boolean;
  snapshot: AppSnapshot;
  native: boolean;
}) {
  const composing = useRef(false);
  const commandHeld = useRef(false);
  const dualWebview = native && snapshot.capabilities.nativeHistory;
  const macCommandHints = snapshot.capabilities.platform === 'macos';

  const sendForwarded = useEffectEvent((payload: ForwardedClipboardKey) => {
    if (dualWebview) {
      void invoke('clipboard_key_forward', { event: payload }).catch(() => {});
      return;
    }
    if (payload.focusClipboard && document.activeElement instanceof HTMLElement && document.activeElement.closest('.clipboard-right-panes')) {
      document.activeElement.blur();
    }
    dispatchForwardedClipboardKey(payload);
  });

  const syncCommandHeld = useEffectEvent((held: boolean) => {
    if (!dualWebview || !macCommandHints || commandHeld.current === held) return;
    commandHeld.current = held;
    sendForwarded({
      eventType: held ? 'keydown' : 'keyup',
      key: 'Meta',
      code: 'MetaLeft',
      metaKey: held,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      focusClipboard: false,
    });
  });

  const onKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (!active || composing.current) return;
    const decision = classifyClipboardRightKey(event, snapshot, native);
    const inTranslatePane = isInTranslatePane(event.target, snapshot);
    if (dualWebview && macCommandHints && !inTranslatePane && !isBlockedTarget(event.target, true) && !snapshot.window.recordsEditorOpen) {
      const held = isQuickPasteModifier(event);
      if (held && event.key === 'Meta') {
        syncCommandHeld(true);
        return;
      }
      if (!held && commandHeld.current) {
        syncCommandHeld(false);
      }
    }
    if (!decision) return;
    event.preventDefault();
    if (!dualWebview) event.stopPropagation();
    if (event.repeat && !decision.repeatable) return;
    if (decision.localAction) {
      const detailEvent = new CustomEvent(CLIPBOARD_DETAIL_ACTION_EVENT, {
        detail: decision.localAction,
        cancelable: true,
      });
      window.dispatchEvent(detailEvent);
      if (detailEvent.defaultPrevented) return;
    }
    if (decision.focusClipboard) syncCommandHeld(false);
    sendForwarded({
      eventType: 'keydown',
      key: event.key || event.code || 'Unidentified',
      code: event.code,
      metaKey: event.metaKey,
      ctrlKey: event.ctrlKey,
      altKey: event.altKey,
      shiftKey: event.shiftKey,
      repeat: event.repeat,
      focusClipboard: decision.focusClipboard,
    });
  });

  const onKeyUp = useEffectEvent((event: KeyboardEvent) => {
    if (!active || !dualWebview || !macCommandHints) return;
    syncCommandHeld(isQuickPasteModifier(event));
  });

  const onTranslateLaunchKey = useEffectEvent(() => {
    const rightPaneVisible = snapshot.window.clipboardDetailVisible || snapshot.window.clipboardTranslationVisible;
    if (!active || !dualWebview || !rightPaneVisible || !document.hasFocus() || composing.current || snapshot.window.recordsEditorOpen) return;
    if (isBlockedTarget(document.activeElement, true)) return;
    const shortcut = clipboardPanelShortcuts(snapshot).find(({ action }) => action === 'translate');
    if (!shortcut?.enabled || shortcut.globalConflict || !shortcut.binding
      || !isClipboardTranslateLaunchKey(shortcut.binding)
      || !clipboardShortcutAvailable(snapshot, native, 'translate')) return;
    sendForwarded({
      eventType: 'keydown',
      key: 't',
      code: 'KeyT',
      metaKey: true,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      repeat: false,
      focusClipboard: false,
    });
  });

  useEffect(() => {
    if (snapshot.window.recordsEditorOpen) syncCommandHeld(false);
  }, [snapshot.window.recordsEditorOpen]);

  useEffect(() => {
    if (!active) {
      syncCommandHeld(false);
      return;
    }
    const handleDown = (event: KeyboardEvent) => onKeyDown(event);
    const handleUp = (event: KeyboardEvent) => onKeyUp(event);
    const handleBlur = () => {
      composing.current = false;
      syncCommandHeld(false);
    };
    const handleCompStart = () => { composing.current = true; };
    const handleCompEnd = () => { composing.current = false; };
    window.addEventListener('keydown', handleDown);
    window.addEventListener('keyup', handleUp, true);
    window.addEventListener('blur', handleBlur);
    window.addEventListener('compositionstart', handleCompStart, true);
    window.addEventListener('compositionend', handleCompEnd, true);
    let disposed = false;
    const subscription = dualWebview
      ? listen('clipboard_translate_requested', () => { if (!disposed) onTranslateLaunchKey(); })
      : null;
    return () => {
      disposed = true;
      composing.current = false;
      syncCommandHeld(false);
      window.removeEventListener('keydown', handleDown);
      window.removeEventListener('keyup', handleUp, true);
      window.removeEventListener('blur', handleBlur);
      window.removeEventListener('compositionstart', handleCompStart, true);
      window.removeEventListener('compositionend', handleCompEnd, true);
      if (subscription) void subscription.then((remove) => remove()).catch(() => {});
    };
  }, [active, dualWebview]);
}
