const DIALOG_FOCUSABLE_SELECTOR = [
  'button:not(:disabled)',
  'input:not(:disabled)',
  'textarea:not(:disabled)',
  'select:not(:disabled)',
  '[href]',
  '[tabindex]:not([tabindex="-1"])',
].join(', ');

function isElementFocusable(element: HTMLElement) {
  if (element.tabIndex < 0 || element.hidden) return false;
  if ('disabled' in element && Boolean((element as HTMLButtonElement).disabled)) return false;
  if (element.closest('[inert], [hidden]')) return false;
  return true;
}

export function isPlainDialogKey(event: KeyboardEvent, key: string) {
  return !event.isComposing
    && event.keyCode !== 229
    && event.key === key
    && !event.metaKey
    && !event.ctrlKey
    && !event.altKey
    && !event.shiftKey;
}

export function handleDialogEscape(event: KeyboardEvent, onEscape: () => void): boolean {
  if (event.key !== 'Escape' || event.isComposing || event.keyCode === 229) return false;
  const modified = event.metaKey || event.ctrlKey || event.altKey || event.shiftKey;
  event.preventDefault();
  event.stopPropagation();
  if (!event.repeat && !modified) onEscape();
  return true;
}

export function dialogFocusables(container: HTMLElement): HTMLElement[] {
  return [...container.querySelectorAll<HTMLElement>(DIALOG_FOCUSABLE_SELECTOR)]
    .filter(isElementFocusable);
}

export function focusDialogInitial(container: HTMLElement): HTMLElement {
  const marked = [...container.querySelectorAll<HTMLElement>('[data-initial-focus]')]
    .find(isElementFocusable);
  const target = marked ?? dialogFocusables(container)[0] ?? container;
  target.focus({ preventScroll: true });
  return target;
}

export function trapDialogTab(event: KeyboardEvent, container: HTMLElement): boolean {
  if (event.key !== 'Tab' || event.isComposing || event.keyCode === 229) return false;
  const focusables = dialogFocusables(container);
  if (focusables.length === 0) {
    event.preventDefault();
    return true;
  }
  const first = focusables[0];
  const last = focusables[focusables.length - 1];
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || active === container || !container.contains(active)) {
      event.preventDefault();
      last.focus({ preventScroll: true });
    }
  } else if (active === last || !container.contains(active)) {
    event.preventDefault();
    first.focus({ preventScroll: true });
  }
  return true;
}

export function restoreDialogFocus(trigger: Element | null) {
  if (!(trigger instanceof HTMLElement) || !trigger.isConnected) return;
  if (trigger.hidden || trigger.closest('[inert], [hidden]')) return;
  if ('disabled' in trigger && Boolean((trigger as HTMLButtonElement).disabled)) return;
  trigger.focus({ preventScroll: true });
}

export function handleDialogActionArrows(
  event: KeyboardEvent,
  container: HTMLElement,
  selector = '.clipboard-delete-confirm-actions button:not(:disabled), .clipboard-editor-actions button:not(:disabled), .settings-dialog-actions button:not(:disabled):not([aria-disabled="true"])',
  allowVertical = false,
): boolean {
  if (event.isComposing || event.keyCode === 229) return false;
  if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return false;
  const isNext = event.key === 'ArrowRight' || (allowVertical && event.key === 'ArrowDown');
  const isPrev = event.key === 'ArrowLeft' || (allowVertical && event.key === 'ArrowUp');
  if (!isNext && !isPrev) return false;
  const activeEl = document.activeElement;
  if (activeEl instanceof HTMLInputElement || activeEl instanceof HTMLTextAreaElement || activeEl instanceof HTMLSelectElement) {
    return false;
  }
  if (
    (activeEl instanceof Element && activeEl.closest('[data-dialog-arrow-owner="true"]'))
    || (event.target instanceof Element && event.target.closest('[data-dialog-arrow-owner="true"]'))
  ) {
    return false;
  }
  const buttons = [...container.querySelectorAll<HTMLButtonElement>(selector)]
    .filter((btn) => !btn.hidden && !btn.closest('[inert], [hidden]'));
  if (buttons.length < 2) return false;
  event.preventDefault();
  event.stopPropagation();
  const currentIndex = activeEl instanceof HTMLButtonElement ? buttons.indexOf(activeEl) : -1;
  const step = isNext ? 1 : -1;
  const nextIndex = currentIndex < 0
    ? (step > 0 ? 0 : buttons.length - 1)
    : (currentIndex + step + buttons.length) % buttons.length;
  buttons[nextIndex]?.focus({ preventScroll: true });
  return true;
}
