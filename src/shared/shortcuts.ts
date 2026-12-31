import type { Translate } from './i18n';

export const recordWindowActions = ['pin', 'showShortcuts', 'focusSearch', 'openSettings'] as const;
export const globalTranslationActions = ['openTranslation', 'screenshotTranslation'] as const;
export const generalShortcutActions = [...globalTranslationActions, ...recordWindowActions] as const;
export const shortcutActions = [...globalTranslationActions, ...recordWindowActions] as const;

export const shortcutTitles = {
  openTranslation: 'quickTranslate', screenshotTranslation: 'screenshotTranslate', pin: 'pinWindow', showShortcuts: 'showShortcuts', focusSearch: 'focusSearch', openSettings: 'openSettings',
} as const;
export type ShortcutAction = typeof shortcutActions[number];
export type ShortcutModifier = 'control' | 'alt' | 'shift' | 'meta';

export interface KeyBinding {
  code: string;
  modifiers: ShortcutModifier[];
}

export type TranslationShortcuts = Record<ShortcutAction, KeyBinding | null>;

export const defaultClipboardBinding: KeyBinding = { code: 'KeyC', modifiers: ['alt'] };

const modifierOrder: ShortcutModifier[] = ['control', 'alt', 'shift', 'meta'];

export function defaultTranslationShortcuts(primary: 'meta' | 'control'): TranslationShortcuts {
  const key = (code: string, ...extra: ShortcutModifier[]): KeyBinding => ({ code, modifiers: normalizeModifiers([primary, ...extra]) });
  return {
    openTranslation: { code: 'KeyT', modifiers: ['alt'] },
    screenshotTranslation: { code: 'KeyA', modifiers: ['alt'] },
    pin: key('KeyP', 'alt'),
    showShortcuts: key('KeyK'),
    focusSearch: key('KeyF'),
    openSettings: key('Comma'),
  };
}

export function normalizeBinding(binding: KeyBinding): KeyBinding | null {
  const code = binding.code === 'NumpadEnter' ? 'Enter' : binding.code;
  if (!/^[A-Z][A-Za-z0-9]+$/.test(code) || code === 'Unidentified') return null;
  const modifiers = normalizeModifiers(binding.modifiers);
  if (modifiers.length !== binding.modifiers.length) return null;
  return { code, modifiers };
}

export function sameBinding(left: KeyBinding, right: KeyBinding) {
  const a = normalizeBinding(left);
  const b = normalizeBinding(right);
  return Boolean(a && b && a.code === b.code && a.modifiers.join('+') === b.modifiers.join('+'));
}

export function isFunctionKey(code: string) {
  return /^F([1-9]|1[0-9]|2[0-4])$/.test(code);
}

export function shortcutError(action: ShortcutAction | 'clipboard', binding: KeyBinding | null, current: TranslationShortcuts, clipboard: KeyBinding | null = defaultClipboardBinding) {
  if (!binding) return null;
  const value = normalizeBinding(binding);
  if (!value) return 'shortcut_key';
  const globalTranslation = (candidate: string) => globalTranslationActions.some((entry) => entry === candidate);
  if ((action === 'clipboard' || globalTranslation(action)) && value.modifiers.length === 0 && !isFunctionKey(value.code)) {
    return 'shortcut_global_modifier';
  }
  if (value.code === 'KeyC' && value.modifiers.length === 1 && (value.modifiers[0] === 'meta' || value.modifiers[0] === 'control')) {
    return 'shortcut_reserved_fixed';
  }
  if (clipboard && sameBinding(value, clipboard)) return 'shortcut_clipboard';
  const conflict = shortcutActions.find((other) => other !== action
    && current[other] && sameBinding(current[other], value));
  return conflict ? `shortcut_conflict:${conflict}` : null;
}

export function bindingFromEvent(event: { code?: string; key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean }): KeyBinding | null {
  let code = event.code && event.code !== 'Unidentified' ? event.code : codeFromKey(event.key);
  if (code === 'NumpadEnter') code = 'Enter';
  if (!code || modifierKey(code) && (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey)) return null;
  const modifiers = modifierOrder.filter((modifier) => ({ control: event.ctrlKey, alt: event.altKey, shift: event.shiftKey, meta: event.metaKey })[modifier]);
  return { code, modifiers };
}

export function matchesBinding(binding: KeyBinding | null, event: { code?: string; key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean }) {
  const pressed = bindingFromEvent(event);
  return Boolean(binding && pressed && sameBinding(binding, pressed));
}

const ARIA_MODIFIER_MAP: Readonly<Record<ShortcutModifier, string>> = {
  control: 'Control',
  alt: 'Alt',
  shift: 'Shift',
  meta: 'Meta',
};

export function ariaKeyShortcuts(binding: KeyBinding | null | undefined, primaryModifier?: 'meta' | 'control') {
  const value = binding && normalizeBinding(binding);
  if (!value) return undefined;
  let key = value.code;
  if (key.startsWith('Key')) key = key.slice(3);
  else if (key.startsWith('Digit')) key = key.slice(5);
  const modifiers = new Set<ShortcutModifier>(
    primaryModifier === 'control'
      ? value.modifiers.map((modifier) => (modifier === 'meta' ? 'control' : modifier))
      : value.modifiers,
  );
  const ordered = modifierOrder.filter((modifier) => modifiers.has(modifier));
  return [...ordered.map((modifier) => ARIA_MODIFIER_MAP[modifier]), key].join('+');
}

const ERROR_MODIFIER_MAP: Readonly<Record<string, ShortcutModifier>> = {
  control: 'control',
  ctrl: 'control',
  alt: 'alt',
  option: 'alt',
  shift: 'shift',
  super: 'meta',
  meta: 'meta',
  cmd: 'meta',
  command: 'meta',
  win: 'meta',
};

const ERROR_KEY_CODE_MAP: Readonly<Record<string, string>> = {
  backquote: 'Backquote',
  minus: 'Minus',
  equal: 'Equal',
  bracketleft: 'BracketLeft',
  bracketright: 'BracketRight',
  backslash: 'Backslash',
  semicolon: 'Semicolon',
  quote: 'Quote',
  comma: 'Comma',
  period: 'Period',
  slash: 'Slash',
  space: 'Space',
  tab: 'Tab',
  enter: 'Enter',
  return: 'Enter',
  escape: 'Escape',
  esc: 'Escape',
  backspace: 'Backspace',
  arrowup: 'ArrowUp',
  arrowdown: 'ArrowDown',
  arrowleft: 'ArrowLeft',
  arrowright: 'ArrowRight',
};

function parseShortcutErrorToken(raw: string): KeyBinding | null {
  const parts = raw.split('+').map((part) => part.trim()).filter(Boolean);
  if (parts.length === 0) return null;
  const modifiers: ShortcutModifier[] = [];
  for (const part of parts.slice(0, -1)) {
    const mod = ERROR_MODIFIER_MAP[part.toLowerCase()];
    if (!mod) return null;
    modifiers.push(mod);
  }
  const rawKey = parts[parts.length - 1];
  const lower = rawKey.toLowerCase();
  let code = ERROR_KEY_CODE_MAP[lower];
  if (!code) {
    if (/^f([1-9]|1[0-9]|2[0-4])$/i.test(rawKey)) {
      code = rawKey.toUpperCase();
    } else if (/^key[a-z]$/i.test(rawKey)) {
      code = `Key${rawKey.slice(3).toUpperCase()}`;
    } else if (/^digit[0-9]$/i.test(rawKey)) {
      code = `Digit${rawKey.slice(5)}`;
    } else if (/^[a-z]$/i.test(rawKey)) {
      code = `Key${rawKey.toUpperCase()}`;
    } else if (/^[0-9]$/.test(rawKey)) {
      code = `Digit${rawKey}`;
    } else {
      return null;
    }
  }
  return normalizeBinding({ code, modifiers });
}

export function isBindingInShortcutErrors(
  binding: KeyBinding | null | undefined,
  errors: readonly string[],
): boolean {
  const normalized = binding && normalizeBinding(binding);
  if (!normalized || errors.length === 0) return false;
  return errors.some((entry) => {
    const parsed = parseShortcutErrorToken(entry.trim());
    return Boolean(parsed && sameBinding(parsed, normalized));
  });
}

export function formatShortcutErrorList(errors: readonly string[], macos: boolean, t: Translate): string {
  return errors
    .map((entry) => entry.trim())
    .filter(Boolean)
    .map((entry) => {
      const binding = parseShortcutErrorToken(entry);
      if (!binding) return entry;
      const labels = keycapLabels(binding, macos, t);
      return macos ? labels.join('') : labels.join('+');
    })
    .join(', ');
}

export function keycapLabels(binding: KeyBinding, macos: boolean, t: Translate) {
  const symbols = macos
    ? { control: '⌃', alt: '⌥', shift: '⇧', meta: '⌘' }
    : { control: 'Ctrl', alt: 'Alt', shift: 'Shift', meta: 'Win' };
  const names: Record<string, string> = { Enter: '↵', Tab: 'Tab', Escape: 'Esc', Backspace: '⌫', Space: 'Space', ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→', Backquote: '`', Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']', Backslash: '\\', Semicolon: ';', Quote: '\'', Comma: ',', Period: '.', Slash: '/' };
  const modifier = modifierKey(binding.code);
  const key = (modifier ? `${t(binding.code.endsWith('Left') ? 'shortcutLeft' : 'shortcutRight')} ${symbols[modifier]}` : names[binding.code]) ?? (binding.code.startsWith('Key') ? binding.code.slice(3) : binding.code.startsWith('Digit') ? binding.code.slice(5) : binding.code);
  return [...normalizeModifiers(binding.modifiers).map((modifier) => symbols[modifier]), key];
}

function normalizeModifiers(modifiers: readonly string[]): ShortcutModifier[] {
  return modifierOrder.filter((modifier) => modifiers.includes(modifier));
}

function codeFromKey(key: string) {
  if (/^(Enter|Backspace|Delete|Escape|Tab|Home|End|PageUp|PageDown|Arrow(Up|Down|Left|Right)|F[0-9]+)$/.test(key)) return key;
  if (key === ' ') return 'Space';
  if (key === ',') return 'Comma';
  if (key === '`') return 'Backquote';
  if (/^[a-zA-Z]$/.test(key)) return `Key${key.toUpperCase()}`;
  if (/^[0-9]$/.test(key)) return `Digit${key}`;
  return '';
}

export function editsText(event: KeyboardEvent) {
  if (!(event.target instanceof HTMLElement) || !event.target.closest('input, textarea, [contenteditable=true]')) return false;
  if (event.metaKey || event.ctrlKey) {
    return ['KeyA', 'KeyC', 'KeyV', 'KeyX', 'KeyZ'].includes(event.code) && !(event.metaKey && event.ctrlKey) && !event.altKey
      && (!event.shiftKey || event.code === 'KeyZ');
  }
  return event.key.length === 1 || ['Backspace', 'Delete', 'ArrowLeft', 'ArrowRight', 'Home', 'End', 'Dead'].includes(event.key);
}

export function modifierKey(code: string): ShortcutModifier | undefined {
  if (!/^(Meta|Control|Alt|Shift)(Left|Right)$/.test(code)) return;
  return code.replace(/Left|Right/, '').toLowerCase() as ShortcutModifier;
}

export function createBlurRepeatGuard() {
  let pendingKey: string | null = null;
  let staleAfterBlurKey: string | null = null;

  return {
    arm(keyId: string) {
      if (!keyId) return;
      pendingKey = keyId;
      staleAfterBlurKey = null;
    },
    onBlur() {
      if (pendingKey) {
        staleAfterBlurKey = pendingKey;
        pendingKey = null;
      }
    },
    onKeyUp(keyId: string) {
      if (keyId && staleAfterBlurKey === keyId) {
        staleAfterBlurKey = null;
      }
    },
    isRepeat(event: Pick<KeyboardEvent, 'code' | 'key' | 'repeat'>): boolean {
      const keyId = event.code || event.key;
      if (!event.repeat) {
        if (staleAfterBlurKey) staleAfterBlurKey = null;
        return false;
      }
      if (keyId && staleAfterBlurKey === keyId) {
        staleAfterBlurKey = null;
        return false;
      }
      return true;
    },
    reset() {
      pendingKey = null;
      staleAfterBlurKey = null;
    },
  };
}

export function listenForModifierTaps() {
  let pending: { code: string; target: EventTarget | null; started: number } | undefined;
  const down = (event: KeyboardEvent) => {
    if (!event.isTrusted) return;
    const modifier = modifierKey(event.code);
    const held = Number(event.metaKey) + Number(event.ctrlKey) + Number(event.altKey) + Number(event.shiftKey);
    pending = modifier && held === 1 && !event.repeat ? { code: event.code, target: event.target, started: event.timeStamp } : undefined;
  };
  const up = (event: KeyboardEvent) => {
    const tap = pending;
    pending = undefined;
    if (!event.isTrusted || tap?.code !== event.code || tap.target !== event.target || event.timeStamp - tap.started > 500) return;
    event.target?.dispatchEvent(new KeyboardEvent('keydown', { code: event.code, key: event.key, bubbles: true, cancelable: true }));
  };
  const cancel = () => { pending = undefined; };
  window.addEventListener('keydown', down, true);
  window.addEventListener('keyup', up, true);
  window.addEventListener('blur', cancel);
  const interruptions = ['pointerdown', 'wheel', 'copy', 'cut', 'paste', 'beforeinput', 'selectionchange'];
  for (const type of interruptions) window.addEventListener(type, cancel, true);
  return () => {
    window.removeEventListener('keydown', down, true);
    window.removeEventListener('keyup', up, true);
    window.removeEventListener('blur', cancel);
    for (const type of interruptions) window.removeEventListener(type, cancel, true);
  };
}
