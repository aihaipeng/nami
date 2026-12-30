import { useEffect, useEffectEvent, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { translationShortcutEnabled, type AppSnapshot } from './contracts';
import {
  clipboardCategoryArrowDirection,
  clipboardGlobalBindings,
  clipboardKeyAction,
  clipboardPanelShortcuts,
  clipboardShortcutAvailable,
  detailPageScrollDirection,
  eventTargetElement,
  hasActiveTextSelection,
  isClipboardClearHistoryKey,
  isClipboardCopyBindingTaken,
  isClipboardCopyKey,
  isQuickPasteModifier,
  quickPasteDigitSlot,
} from './clipboardShortcuts';
import { matchesBinding, recordWindowActions, sameBinding } from './shortcuts';

export const CLIPBOARD_BLOCKING_OVERLAY_SELECTOR = '.clipboard-editor-layer, .clipboard-context-menu, .history-shortcuts-panel:not([data-closing=true]), .language-popover, .clipboard-navigation-confirm, .clipboard-delete-confirm, .bookmark-dialog';
const EXCLUDED_CONTAINERS = '.translation-panel, .preview-bar';
export const CLIPBOARD_DETAIL_ACTION_EVENT = 'nami:clipboard-detail-action';
// Cross-platform: single-webview Windows hosts list and detail in one DOM; notify Clipboard synchronously
// when a detail modal opens so quick-paste badges clear before records_editor_set async IPC echoes back.
export const CLIPBOARD_CLEAR_COMMAND_HINTS_EVENT = 'nami:clipboard-clear-command-hints';

export function dispatchClearClipboardCommandHints() {
  window.dispatchEvent(new Event(CLIPBOARD_CLEAR_COMMAND_HINTS_EVENT));
}

export type ClipboardDetailAction = 'note' | 'delete' | 'favorite' | 'copy' | 'paste' | 'derivedCopy' | 'derivedPaste' | 'cycleView' | 'pageUp' | 'pageDown';

export function dispatchClipboardDetailAction(action: ClipboardDetailAction): boolean {
  const detailEvent = new CustomEvent(CLIPBOARD_DETAIL_ACTION_EVENT, {
    detail: action,
    cancelable: true,
  });
  window.dispatchEvent(detailEvent);
  return detailEvent.defaultPrevented;
}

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
  localAction?: ClipboardDetailAction;
  noForward?: boolean;
}

function isBlockedTarget(target: EventTarget | null, nativeHistory: boolean) {
  if (document.querySelector(CLIPBOARD_BLOCKING_OVERLAY_SELECTOR)) return true;
  const element = eventTargetElement(target);
  if (element) {
    if (element.closest('input, textarea, [contenteditable=true], [role=dialog], [role=menu], [role=listbox]')) return true;
    if (element.closest(EXCLUDED_CONTAINERS)) return true;
    if (!nativeHistory && !element.closest('.clipboard-right-panes')) return true;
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
    || !snapshot.window.clipboardDetailVisible
    || snapshot.window.recordsEditorOpen) return null;
  if (isBlockedTarget(event.target, snapshot.capabilities.nativeHistory)) return null;

  const target = event.target;
  const inTranslateView = Boolean(snapshot.window.clipboardDetailTranslate);
  if (target instanceof Element) {
    if (target.closest('[role=scrollbar]') && detailPageScrollDirection(event) !== null) return null;
  }

  const plain = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
  const shiftOnly = event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey;
  if (plain && event.key === 'Escape') return null;

  const shortcuts = clipboardPanelShortcuts(snapshot);
  const localAvailable = shortcuts.filter(({ action, enabled, globalConflict, binding }) =>
    Boolean(binding && enabled && !globalConflict && clipboardShortcutAvailable(snapshot, native, action)));
  const preferences = snapshot.translationPreferences;

  if (!snapshot.shortcutsDisabled) {
    for (const windowAction of recordWindowActions) {
      if (windowAction === 'openSettings') continue;
      const binding = preferences.shortcuts[windowAction];
      if (!binding || !translationShortcutEnabled(preferences, windowAction)) continue;
      if (localAvailable.some((local) => local.binding && sameBinding(local.binding, binding))) continue;
      if (matchesBinding(binding, event)) {
        return { focusClipboard: windowAction !== 'pin', repeatable: false };
      }
    }
  }

  const action = clipboardKeyAction(shortcuts, event);
  if (action === 'preview') return null;
  const globalBinding = clipboardGlobalBindings(snapshot).some((binding) => matchesBinding(binding, event));
  if (!action && globalBinding) return null;

  if (!snapshot.shortcutsDisabled
    && !action
    && native && !snapshot.storageError
    && isClipboardClearHistoryKey(event, snapshot.capabilities.primaryModifier)) {
    return { focusClipboard: true, repeatable: false };
  }

  if (!snapshot.shortcutsDisabled
    && !action
    && native && !snapshot.storageError && snapshot.capabilities.clipboardWrite
    && isClipboardCopyKey(event, snapshot.capabilities.primaryModifier)) {
    if (hasActiveTextSelection(target)) return null;
    return {
      focusClipboard: false,
      repeatable: false,
      localAction: 'copy',
      ...(inTranslateView ? { noForward: true } : {}),
    };
  }

  const quickPaste = native && snapshot.capabilities.autoPaste && !snapshot.storageError;
  if (!inTranslateView && quickPaste && isQuickPasteModifier(event, snapshot.capabilities.primaryModifier)) {
    if (quickPasteDigitSlot(event.code, shortcuts, snapshot) !== null) {
      return { focusClipboard: false, repeatable: false };
    }
  }

  if (plain && !action && event.key === 'Tab') {
    return { focusClipboard: false, repeatable: false, localAction: 'cycleView', noForward: true };
  }

  if (shiftOnly && !action && event.key === 'Tab') {
    return { focusClipboard: true, repeatable: false };
  }

  if (clipboardCategoryArrowDirection(shortcuts, snapshot, event, null) !== 0) {
    return { focusClipboard: true, repeatable: false };
  }

  if (plain && !action && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
    return { focusClipboard: true, repeatable: true };
  }

  if (plain && !action && event.key === 'Enter') {
    if (target instanceof HTMLButtonElement || target instanceof HTMLAnchorElement) return null;
    if (inTranslateView) {
      return { focusClipboard: false, repeatable: false, localAction: 'paste', noForward: true };
    }
    return { focusClipboard: false, repeatable: false, localAction: 'paste' };
  }

  if (action && clipboardShortcutAvailable(snapshot, native, action)) {
    const localAction = snapshot.window.clipboardDetailVisible && (action === 'note' || action === 'delete' || action === 'favorite')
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
  const copyKeydownHandled = useRef(false);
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

  const commandHintsBlocked = Boolean(
    snapshot.window.recordsEditorOpen
    || snapshot.window.clipboardDetailTranslate
    || snapshot.shortcutsDisabled,
  );

  const onKeyDown = useEffectEvent((event: KeyboardEvent) => {
    if (!active || composing.current) return;
    const decision = classifyClipboardRightKey(event, snapshot, native);
    if (dualWebview && macCommandHints) {
      const held = isQuickPasteModifier(event, snapshot.capabilities.primaryModifier);
      const wantsActivate = !event.repeat && held && event.key === 'Meta';
      if (wantsActivate || commandHeld.current) {
        if (commandHintsBlocked || isBlockedTarget(event.target, true)) {
          if (commandHeld.current) syncCommandHeld(false);
        } else if (wantsActivate) {
          syncCommandHeld(true);
          return;
        } else if (!held && commandHeld.current) {
          syncCommandHeld(false);
        }
      }
    }
    if (!decision) return;
    event.preventDefault();
    if (!dualWebview) event.stopPropagation();
    if (event.repeat && !decision.repeatable) return;
    if (decision.localAction) {
      if (decision.localAction === 'note' || decision.localAction === 'delete' || decision.localAction === 'favorite') {
        syncCommandHeld(false);
        // Cross-platform: clear single-webview Windows Ctrl badges synchronously before modal IPC completes.
        if (!dualWebview) dispatchClearClipboardCommandHints();
      }
      if (decision.localAction === 'copy') {
        copyKeydownHandled.current = true;
        queueMicrotask(() => { copyKeydownHandled.current = false; });
      }
      if (dispatchClipboardDetailAction(decision.localAction)) return;
    }
    if (decision.noForward) return;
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

  const onCopy = useEffectEvent((event: ClipboardEvent) => {
    if (!active || composing.current || event.defaultPrevented) return;
    if (copyKeydownHandled.current) return;
    if (!snapshot.window.clipboardVisible
      || !snapshot.window.clipboardDetailVisible
      || snapshot.window.recordsEditorOpen) return;
    if (!native || snapshot.storageError || !snapshot.capabilities.clipboardWrite) return;
    if (isBlockedTarget(event.target, snapshot.capabilities.nativeHistory)) return;
    if (hasActiveTextSelection(event.target)) return;
    const shortcuts = clipboardPanelShortcuts(snapshot);
    if (isClipboardCopyBindingTaken(shortcuts, snapshot)) return;
    event.preventDefault();
    if (!dualWebview) event.stopPropagation();
    dispatchClipboardDetailAction('copy');
  });

  const onKeyUp = useEffectEvent((event: KeyboardEvent) => {
    if (!active || !dualWebview || !macCommandHints || !commandHeld.current) return;
    if (!isQuickPasteModifier(event, snapshot.capabilities.primaryModifier)
      || commandHintsBlocked
      || isBlockedTarget(event.target, true)) {
      syncCommandHeld(false);
    }
  });

  useEffect(() => {
    if (commandHintsBlocked) {
      syncCommandHeld(false);
    }
  }, [commandHintsBlocked]);

  useEffect(() => {
    if (!active) {
      syncCommandHeld(false);
      return;
    }
    const handleDown = (event: KeyboardEvent) => onKeyDown(event);
    const handleCopy = (event: ClipboardEvent) => onCopy(event);
    const handleUp = (event: KeyboardEvent) => onKeyUp(event);
    const handleBlur = () => {
      composing.current = false;
      syncCommandHeld(false);
    };
    const handleCompStart = () => { composing.current = true; };
    const handleCompEnd = () => { composing.current = false; };
    window.addEventListener('keydown', handleDown);
    window.addEventListener('copy', handleCopy);
    window.addEventListener('keyup', handleUp, true);
    window.addEventListener('blur', handleBlur);
    window.addEventListener('compositionstart', handleCompStart, true);
    window.addEventListener('compositionend', handleCompEnd, true);
    return () => {
      composing.current = false;
      syncCommandHeld(false);
      window.removeEventListener('keydown', handleDown);
      window.removeEventListener('copy', handleCopy);
      window.removeEventListener('keyup', handleUp, true);
      window.removeEventListener('blur', handleBlur);
      window.removeEventListener('compositionstart', handleCompStart, true);
      window.removeEventListener('compositionend', handleCompEnd, true);
    };
  }, [active]);
}
