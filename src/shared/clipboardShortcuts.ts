import { translationShortcutEnabled, type AppSnapshot } from './contracts';
import type { ClipboardSearchOptions } from './clipboardSearch';
import type { MessageKey } from './i18n';
import type { SmartViewsOptions } from './smartViews';
import { bindingFromEvent, editsText, globalTranslationActions, recordWindowActions, sameBinding, shortcutActions, type KeyBinding } from './shortcuts';

export const sharedRecordActions = ['preview', 'note', 'favorite', 'pin', 'delete'] as const;
export const clipboardOnlyActions = ['openTarget', 'translate', 'pastePlain'] as const;
export const clipboardRecordActions = [...sharedRecordActions, ...clipboardOnlyActions] as const;
export const customizableClipboardRecordActions = ['pastePlain', 'translate', 'pin', 'favorite', 'delete'] as const;
export const fixedClipboardRecordActions = ['preview', 'openTarget', 'note'] as const;
export type ClipboardRecordAction = typeof clipboardRecordActions[number];
export type CustomizableClipboardRecordAction = typeof customizableClipboardRecordActions[number];
type RecordShortcut = { binding: KeyBinding | null; enabled: boolean };
export type RecordsOpenFocus = 'search' | 'list';
export const clipboardLeftClickActions = ['clickPaste', 'doubleClickPaste', 'clickCopy', 'doubleClickCopy', 'none'] as const;
export type ClipboardLeftClickAction = typeof clipboardLeftClickActions[number];
export const DEFAULT_LEFT_CLICK_ACTION: ClipboardLeftClickAction = 'clickPaste';
export const clipboardMiddleClickActions = ['paste', 'copy', 'toggleDetail', 'none'] as const;
export type ClipboardMiddleClickAction = typeof clipboardMiddleClickActions[number];
export const DEFAULT_MIDDLE_CLICK_ACTION: ClipboardMiddleClickAction = 'none';
export const MIN_HOVER_PREVIEW_DELAY_MS = 200;
export const DEFAULT_HOVER_PREVIEW_DELAY_MS = 1000;
export const MAX_HOVER_PREVIEW_DELAY_MS = 3000;
export const HOVER_PREVIEW_DELAY_STEP_MS = 100;

export function normalizeClipboardLeftClickAction(value: unknown): ClipboardLeftClickAction {
  if (value === 'paste') return 'clickPaste';
  if (value === 'copy') return 'clickCopy';
  return typeof value === 'string' && (clipboardLeftClickActions as readonly string[]).includes(value)
    ? (value as ClipboardLeftClickAction)
    : DEFAULT_LEFT_CLICK_ACTION;
}

export function normalizeClipboardMiddleClickAction(value: unknown): ClipboardMiddleClickAction {
  return typeof value === 'string' && (clipboardMiddleClickActions as readonly string[]).includes(value)
    ? (value as ClipboardMiddleClickAction)
    : DEFAULT_MIDDLE_CLICK_ACTION;
}
export const MIN_TEXT_CAPTURE_MB = 1;
export const DEFAULT_MAX_TEXT_CAPTURE_MB = 16;
export const MAX_TEXT_CAPTURE_MB = 16;
export const MIN_IMAGE_CAPTURE_MB = 1;
export const DEFAULT_MAX_IMAGE_CAPTURE_MB = 64;
export const MAX_IMAGE_CAPTURE_MB = 64;
export const MIN_CLIPBOARD_IMAGE_HEIGHT = 32;
export const DEFAULT_CLIPBOARD_IMAGE_HEIGHT = 50;
export const MAX_CLIPBOARD_IMAGE_HEIGHT = 200;
export function normalizeClipboardImageHeight(value?: number) {
  return typeof value === 'number'
    && Number.isInteger(value)
    && value >= MIN_CLIPBOARD_IMAGE_HEIGHT
    && value <= MAX_CLIPBOARD_IMAGE_HEIGHT
    ? value
    : DEFAULT_CLIPBOARD_IMAGE_HEIGHT;
}
export const deleteConfirmPolicies = ['marked', 'always', 'never'] as const;
export type DeleteConfirmPolicy = typeof deleteConfirmPolicies[number];
export const DEFAULT_DELETE_CONFIRM_POLICY: DeleteConfirmPolicy = 'marked';

export function normalizeDeleteConfirmPolicy(value: unknown): DeleteConfirmPolicy {
  return typeof value === 'string' && (deleteConfirmPolicies as readonly string[]).includes(value)
    ? (value as DeleteConfirmPolicy)
    : DEFAULT_DELETE_CONFIRM_POLICY;
}

export function shouldConfirmRecordDelete(
  policy: DeleteConfirmPolicy | undefined,
  isPinned: boolean,
  isBookmarked: boolean,
): boolean {
  if (policy === 'never') return false;
  if (policy === 'always') return true;
  return isPinned || isBookmarked;
}

export const QUICK_PASTE_DIGITS = [1, 2, 3, 4, 5, 6, 7, 8, 9] as const;

export type ClipboardControls = {
  search?: ClipboardSearchOptions;
  recordsOpenFocus?: RecordsOpenFocus;
  previewLines?: { clipboard: number };
  imageHeight?: number;
  leftClickAction?: ClipboardLeftClickAction;
  middleClickAction?: ClipboardMiddleClickAction;
  hoverPreviewEnabled?: boolean;
  hoverPreviewDelayMs?: number;
  linkPreviewEnabled?: boolean;
  smartViews?: SmartViewsOptions;
  autoImageOcr?: boolean;
  promoteOnPaste?: boolean;
  deleteConfirmPolicy?: DeleteConfirmPolicy;
  keepSearchOnHide?: boolean;
  keepFilterOnHide?: boolean;
  clearOnQuit?: boolean;
  showInvisibleCharacters?: boolean;
  shortcuts: Record<ClipboardRecordAction, RecordShortcut>;
};

export function defaultClipboardShortcuts(primary: 'meta' | 'control') {
  const shortcut = (code: string, modifiers: KeyBinding['modifiers'] = [primary]) => ({ enabled: true, binding: { code, modifiers } });
  return {
    openTarget: shortcut('KeyO', [primary]),
    pastePlain: shortcut('Enter', [primary]),
    preview: shortcut('Space', []),
    note: shortcut('KeyN'), translate: shortcut('KeyT'),
    favorite: shortcut('KeyD'), pin: shortcut('KeyP'), delete: shortcut('Backspace', [primary]),
  };
}

export function sameClipboardBinding(left: KeyBinding, right: KeyBinding) {
  return left.code === right.code && left.modifiers.length === right.modifiers.length && left.modifiers.every((key) => right.modifiers.includes(key));
}

export const clipboardShortcutLabels = {
  pastePlain: 'clipboardShortcutPastePlain',
  openTarget: 'clipboardShortcutOpenTarget', preview: 'clipboardShortcutPreview', note: 'toggleRecordNote', translate: 'translation',
  favorite: 'clipboardShortcutFavorite', pin: 'clipboardShortcutPin', delete: 'clipboardShortcutDelete',
} as const satisfies Record<ClipboardRecordAction, MessageKey>;

export function clipboardGlobalBindings(snapshot: AppSnapshot) {
  if (snapshot.shortcutsDisabled) return [];
  const { translationPreferences: preferences } = snapshot;
  return [
    snapshot.clipboardShortcutEnabled ? snapshot.clipboardBinding : null,
    ...([...globalTranslationActions, 'openSettings'] as const)
      .filter((action) => translationShortcutEnabled(preferences, action)).map((action) => preferences.shortcuts[action]),
  ];
}

export function clipboardPanelShortcuts(snapshot: AppSnapshot, actions: readonly ClipboardRecordAction[] = clipboardRecordActions) {
  if (snapshot.shortcutsDisabled) {
    return actions.map((action) => {
      const shortcut = snapshot.clipboardControls.shortcuts[action] ?? defaultClipboardShortcuts(snapshot.capabilities.primaryModifier)[action];
      return { action, ...shortcut, enabled: false, globalConflict: false };
    });
  }
  const globals = clipboardGlobalBindings(snapshot);
  return actions.map((action) => {
    const shortcut = snapshot.clipboardControls.shortcuts[action] ?? defaultClipboardShortcuts(snapshot.capabilities.primaryModifier)[action];
    const { binding } = shortcut;
    const globalConflict = !!binding && globals.some((global) => global && sameBinding(global, binding));
    return { action, ...shortcut, globalConflict };
  });
}

export function clipboardCategoryArrowDirection(
  shortcuts: ReturnType<typeof clipboardPanelShortcuts>,
  snapshot: AppSnapshot,
  event: KeyboardEvent,
  searchInput: HTMLInputElement | null,
) {
  if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return 0;
  const direction = event.key === 'ArrowLeft' || event.code === 'ArrowLeft'
    ? -1
    : event.key === 'ArrowRight' || event.code === 'ArrowRight'
      ? 1
      : 0;
  if (!direction) return 0;
  const target = event.target;
  if (target instanceof HTMLElement && target.closest('input, textarea, [contenteditable=true]')) {
    if (target !== searchInput || searchInput.value.length > 0) return 0;
  }
  const pressed = bindingFromEvent(event);
  if (pressed) {
    if (shortcuts.some((other) => other.enabled && !other.globalConflict && other.binding && sameClipboardBinding(other.binding, pressed))) return 0;
    if (recordWindowActions.some((action) => translationShortcutEnabled(snapshot.translationPreferences, action)
      && snapshot.translationPreferences.shortcuts[action] && sameBinding(snapshot.translationPreferences.shortcuts[action]!, pressed))) return 0;
  }
  return direction;
}

const blockedBrowserPrimaryCodes = new Set([
  'KeyA', 'KeyB', 'KeyD', 'KeyE', 'KeyF', 'KeyG', 'KeyI', 'KeyJ', 'KeyK', 'KeyL',
  'KeyN', 'KeyO', 'KeyP', 'KeyR', 'KeyS', 'KeyT', 'KeyU', 'KeyV', 'KeyX', 'KeyZ',
  'Equal', 'Minus', 'Digit0', 'NumpadAdd', 'NumpadSubtract', 'Numpad0',
  'BracketLeft', 'BracketRight', 'ArrowLeft', 'ArrowRight',
]);

export function isRecordBrowserDefaultNavigation(event: KeyboardEvent) {
  return !event.metaKey && !event.ctrlKey && !event.altKey
    && event.shiftKey && event.key === 'F10';
}

export function isNonNamiClipboardBrowserKey(
  event: KeyboardEvent,
  primaryModifier: 'meta' | 'control',
  inSearchInput: boolean,
) {
  if (isRecordBrowserDefaultNavigation(event) || event.key === 'F5' || event.code === 'F5' || event.key === 'F3' || event.code === 'F3') return true;
  if (!inSearchInput && (event.key === ' ' || event.code === 'Space')) return true;
  if (!inSearchInput && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey
    && (event.key === 'Backspace' || event.key === 'Delete')) return true;
  const primary = primaryModifier === 'meta' ? event.metaKey : event.ctrlKey;
  if (!primary) return false;
  const code = bindingFromEvent(event)?.code ?? event.code;
  if (inSearchInput && (editsText(event) || (!event.altKey && !(event.metaKey && event.ctrlKey)
    && (code === 'KeyV' || primaryModifier === 'meta' && (code === 'ArrowLeft' || code === 'ArrowRight'))))) return false;
  if (code === 'KeyQ' || code === 'KeyH' || code === 'KeyM' || code === 'KeyW' || code === 'Comma') return false;
  return blockedBrowserPrimaryCodes.has(code);
}

export function clipboardShortcutAvailable(snapshot: AppSnapshot, native: boolean, action: ClipboardRecordAction) {
  return action === 'preview' || (native && !snapshot.storageError
    && (action !== 'openTarget' || snapshot.capabilities.clipboardOpenTarget)
    && (action !== 'pastePlain' || snapshot.capabilities.autoPaste));
}

export function clipboardCopyBinding(primaryModifier: 'meta' | 'control'): KeyBinding {
  return { code: 'KeyC', modifiers: [primaryModifier] };
}

export function clipboardClearHistoryBinding(primaryModifier: 'meta' | 'control'): KeyBinding {
  return { code: 'Backspace', modifiers: [primaryModifier, 'alt'] };
}

export type DetailPageScrollDirection = 'pageUp' | 'pageDown';

export function detailPageScrollDirection(event: {
  key: string;
  code?: string;
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
}): DetailPageScrollDirection | null {
  if (event.ctrlKey || event.metaKey || event.shiftKey) return null;
  if (!event.altKey) {
    if (event.key === 'PageDown' || event.code === 'PageDown') return 'pageDown';
    if (event.key === 'PageUp' || event.code === 'PageUp') return 'pageUp';
    return null;
  }
  if (event.key === 'ArrowDown' || event.code === 'ArrowDown') return 'pageDown';
  if (event.key === 'ArrowUp' || event.code === 'ArrowUp') return 'pageUp';
  return null;
}

export function isDetailPageScrollBound(event: KeyboardEvent, snapshot: AppSnapshot): boolean {
  if (snapshot.shortcutsDisabled) return false;
  const pressed = bindingFromEvent(event);
  if (!pressed) return false;
  if (clipboardGlobalBindings(snapshot).some((binding) => Boolean(binding && sameBinding(binding, pressed)))) {
    return true;
  }
  const shortcuts = clipboardPanelShortcuts(snapshot);
  if (clipboardKeyAction(shortcuts, event)) return true;
  return recordWindowActions.some((action) => {
    const binding = snapshot.translationPreferences.shortcuts[action];
    return Boolean(binding && translationShortcutEnabled(snapshot.translationPreferences, action) && sameBinding(binding, pressed));
  });
}

export function isClipboardClearHistoryKey(event: KeyboardEvent, primaryModifier: 'meta' | 'control') {
  const primary = primaryModifier === 'meta' ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  return primary && event.altKey && !event.shiftKey
    && (event.code === 'Backspace' || event.key === 'Backspace');
}

export function isQuickPasteModifier(event: KeyboardEvent, primaryModifier: 'meta' | 'control') {
  const primary = primaryModifier === 'meta' ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  return primary && !event.altKey && !event.shiftKey && !event.isComposing && event.keyCode !== 229;
}

export function isClipboardCopyKey(event: KeyboardEvent, primaryModifier: 'meta' | 'control') {
  const primary = primaryModifier === 'meta' ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  return primary && !event.altKey && !event.shiftKey
    && (event.code === 'KeyC' || event.key.toLowerCase() === 'c' || event.key === 'Copy');
}

export function isClipboardCopyBindingTaken(
  shortcuts: ReturnType<typeof clipboardPanelShortcuts>,
  snapshot: AppSnapshot,
) {
  const copyBinding = clipboardCopyBinding(snapshot.capabilities.primaryModifier);
  return shortcuts.some(({ enabled, globalConflict, binding }) =>
    enabled && !globalConflict && binding && sameClipboardBinding(binding, copyBinding))
    || clipboardGlobalBindings(snapshot).some((binding) => Boolean(binding && sameClipboardBinding(binding, copyBinding)));
}

export function isQuickPasteDigitTaken(
  digit: number,
  shortcuts: ReturnType<typeof clipboardPanelShortcuts>,
  snapshot: AppSnapshot,
) {
  const binding: KeyBinding = { code: `Digit${digit}`, modifiers: [snapshot.capabilities.primaryModifier] };
  return shortcuts.some(({ enabled, globalConflict, binding: local }) =>
    enabled && !globalConflict && local && sameClipboardBinding(local, binding))
    || clipboardGlobalBindings(snapshot).some((global) => Boolean(global && sameBinding(global, binding)))
    || shortcutActions.some((action) => translationShortcutEnabled(snapshot.translationPreferences, action)
      && snapshot.translationPreferences.shortcuts[action]
      && sameBinding(snapshot.translationPreferences.shortcuts[action]!, binding));
}

export function quickPasteDigitSlot(
  code: string,
  shortcuts: ReturnType<typeof clipboardPanelShortcuts>,
  snapshot: AppSnapshot,
): number | null {
  if (snapshot.shortcutsDisabled) return null;
  const match = /^Digit([1-9])$/.exec(code);
  if (!match) return null;
  const digit = Number(match[1]);
  if (isQuickPasteDigitTaken(digit, shortcuts, snapshot)) return null;
  return digit;
}

export function eventTargetElement(target: EventTarget | null): Element | null {
  if (target instanceof Element) return target;
  if (target instanceof Node) return target.parentElement;
  return null;
}

function textInputTarget(target?: EventTarget | null) {
  if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) return target;
  if (document.activeElement instanceof HTMLInputElement || document.activeElement instanceof HTMLTextAreaElement) {
    return document.activeElement;
  }
  return null;
}

export function hasActiveTextSelection(target?: EventTarget | null) {
  const active = textInputTarget(target);
  if (active) {
    return (active.selectionStart ?? 0) !== (active.selectionEnd ?? 0);
  }
  const selection = window.getSelection();
  return Boolean(selection && !selection.isCollapsed && selection.toString().length > 0);
}

export function clipboardKeyAction(shortcuts: ReturnType<typeof clipboardPanelShortcuts>, event: KeyboardEvent) {
  const key = bindingFromEvent(event);
  const action = key && shortcuts.find(({ binding, enabled, globalConflict }) => enabled && !globalConflict && binding && sameClipboardBinding(binding, key))?.action;
  if (!editsText(event)) return action;
  const search = event.target instanceof HTMLInputElement && event.target.type === 'search' ? event.target : null;
  if (!search) return;
  if (action === 'preview' && key?.code === 'Space' && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && !search.value) return action;
  if (action === 'openTarget' && key?.code === 'KeyO' && (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey) return action;
  // Keep the established Option+F/P record actions and let Option+Delete edit a non-empty query.
  if (event.altKey && !event.shiftKey && ((action === 'favorite' && key?.code === 'KeyF') || (action === 'pin' && key?.code === 'KeyP')
    || (action === 'delete' && key?.code === 'Backspace' && !search.value))) return action;
}
