import { Fragment, useEffect, useEffectEvent, useRef, type ReactNode } from 'react';
import { keycapLabels, matchesBinding, modifierKey, sameBinding, type KeyBinding } from './shortcuts';
import type { Translate } from './i18n';
import { FloatingPanel } from './FloatingPanel';
import { RecordShortcutHint } from './RecordShortcutHint';
import { clipboardCopyBinding, hasActiveTextSelection, isRecordBrowserDefaultNavigation } from './clipboardShortcuts';

export interface RecordMenuItem { action: string; label: string; icon: ReactNode; description?: string; disabled?: boolean; destructive?: boolean; active?: boolean; separatorBefore?: boolean; keyHint?: string; shortcut?: { binding: KeyBinding; keys: readonly string[]; aria?: string } | null }

const navigation = ['ArrowDown', 'ArrowUp', 'Home', 'End'];

function recordMenuAllowsBinding({ code, modifiers }: KeyBinding) {
  return code !== 'Escape' && code !== 'Tab' && (modifiers.length > 0 || (code !== 'Enter' && code !== 'Space' && !navigation.includes(code)));
}

export function recordMenuItems(groups: readonly (readonly RecordMenuItem[])[], mac: boolean, t: Translate, bindingFor: (action: string) => KeyBinding | null | undefined) {
  return groups.filter((group) => group.length).flatMap((group, index) => group.map((item, row) => {
    const binding = !item.disabled && bindingFor(item.action);
    const separatorBefore = index > 0 && row === 0;
    if (!binding || !recordMenuAllowsBinding(binding)) return { ...item, separatorBefore, shortcut: null };
    const keys = keycapLabels(binding, mac, t);
    const symbol = keys.at(-1) ?? '';
    const ariaKey = /^[!-~]$/.test(symbol) ? symbol : binding.code;
    const aria = modifierKey(binding.code) ? undefined : [...binding.modifiers.map((modifier) => modifier[0].toUpperCase() + modifier.slice(1)), ariaKey].join('+');
    return { ...item, separatorBefore, shortcut: { binding, keys, aria } };
  }));
}

export function RecordMenu({ x, y, items, mac, label = 'Actions', onClose, onReturnFocus, onAction }: {
  x: number; y: number; items: readonly RecordMenuItem[]; mac: boolean; label?: string;
  onClose: () => void; onReturnFocus: (action?: string) => void; onAction: (action: string) => void;
}) {
  const anchor = useRef<HTMLSpanElement>(null);
  const pointer = useRef({ x, y });
  const copyKeydownHandled = useRef(false);
  const showKeys = items.some((item) => item.shortcut !== undefined);
  const handleMenuCopy = useEffectEvent((event: ClipboardEvent) => {
    if (event.defaultPrevented || copyKeydownHandled.current || hasActiveTextSelection(event.target)) return;
    const copyBinding = clipboardCopyBinding(mac ? 'meta' : 'control');
    const item = items.find((candidate) => !candidate.disabled && candidate.shortcut && sameBinding(candidate.shortcut.binding, copyBinding));
    if (!item) return;
    event.preventDefault();
    event.stopPropagation();
    onReturnFocus(item.action);
    onAction(item.action);
  });
  useEffect(() => {
    const onCopy = (event: ClipboardEvent) => handleMenuCopy(event);
    window.addEventListener('copy', onCopy);
    return () => window.removeEventListener('copy', onCopy);
  }, []);
  return <>
    <span ref={anchor} className="record-menu-anchor" style={{ left: x, top: y }} />
    <FloatingPanel anchor={anchor} onRestoreFocus={() => onReturnFocus()} onClose={onClose} label={label} role="menu" width={showKeys ? 220 : 176} side="bottom" swallowOutside className={`record-context-menu clipboard-context-menu${showKeys ? ' record-context-menu-keys' : ''}`}>
      <div onKeyDown={(event) => {
        if (event.defaultPrevented || event.nativeEvent.isComposing || event.keyCode === 229 || event.key === 'Dead') return;
        const item = items.find((item) => !item.disabled && item.shortcut && matchesBinding(item.shortcut.binding, event));
        if (item) {
          event.preventDefault(); event.stopPropagation();
          if (item.shortcut?.binding.code === 'KeyC') {
            copyKeydownHandled.current = true;
            queueMicrotask(() => { copyKeydownHandled.current = false; });
          }
          if (!event.repeat) { onReturnFocus(item.action); onAction(item.action); }
          return;
        }
        if (!event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && event.key === 'Tab') {
          const tabItem = items.find((candidate) => !candidate.disabled && candidate.keyHint === 'Tab');
          if (tabItem) {
            event.preventDefault();
            event.stopPropagation();
            if (!event.repeat) { onReturnFocus(tabItem.action); onAction(tabItem.action); }
            return;
          }
        }
        if (isRecordBrowserDefaultNavigation(event.nativeEvent)) {
          event.preventDefault(); event.stopPropagation();
          return;
        }
        const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
        if (event.key === 'Enter' || event.key === ' ') {
          if (modified || event.repeat) event.preventDefault();
          return;
        }
        if (modified || !navigation.includes(event.key)) return;
        event.preventDefault();
        const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];
        const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
        const next = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : (current + (event.key === 'ArrowDown' ? 1 : -1) + buttons.length) % buttons.length;
        buttons[next]?.focus();
      }}>
        {items.map((item) => <Fragment key={item.action}>
          {item.separatorBefore && <div role="separator" className="record-menu-divider" />}
          <button type="button" role="menuitem" disabled={item.disabled}
            onPointerMove={(event) => {
              if (item.disabled || document.documentElement.dataset.windowMoving === 'true') return;
              if (pointer.current.x === event.clientX && pointer.current.y === event.clientY) return;
              pointer.current = { x: event.clientX, y: event.clientY };
              if (document.activeElement !== event.currentTarget) event.currentTarget.focus({ preventScroll: true });
            }}
            onClick={() => { if (item.action !== 'note') onReturnFocus(item.action); onAction(item.action); }}
            aria-description={item.description} aria-keyshortcuts={item.shortcut?.aria ?? (item.keyHint === 'Tab' ? 'Tab' : undefined)}
            className={item.destructive ? 'clipboard-menu-delete' : item.action === 'favorite' && item.active ? 'record-favorite' : item.action === 'note' && item.active ? 'record-noted' : undefined}>
            {item.icon}<span className="record-menu-label">{item.label}</span>
            {item.shortcut !== undefined && <RecordShortcutHint keys={item.shortcut?.keys ?? [item.keyHint ?? '—']} separator={mac ? '' : '+'} decorative />}
          </button>
        </Fragment>)}
      </div>
    </FloatingPanel>
  </>;
}
