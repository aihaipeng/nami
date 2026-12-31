import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { suppressHover } from './windowMoveGuard';

let pendingOutsideFocusFrame = 0;

const NON_TEXT_INPUT_TYPES = new Set([
  'button', 'checkbox', 'color', 'file', 'hidden', 'image', 'radio', 'range', 'reset', 'submit',
]);
const INTERACTIVE_CONTROL_SELECTOR = 'button, a[href], label, [role="button"], [role="menuitem"], [role="option"]';
const PANEL_FOCUSABLE_SELECTOR = 'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

function isTabLeavingDialog(container: HTMLElement, shiftKey: boolean): boolean {
  const focusables = [...container.querySelectorAll<HTMLElement>(PANEL_FOCUSABLE_SELECTOR)]
    .filter((el) => el.tabIndex >= 0 && !el.closest('[hidden], [inert]') && (!(el instanceof HTMLInputElement) || el.type !== 'hidden'));
  if (focusables.length <= 1) return true;
  const boundary = shiftKey ? focusables[0] : focusables[focusables.length - 1];
  const activeEl = document.activeElement;
  if (activeEl === boundary || !container.contains(activeEl)) return true;
  if (shiftKey && activeEl === container) return true;
  if (!(activeEl instanceof HTMLElement) || focusables.includes(activeEl)) return false;
  const positionFlag = shiftKey ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
  return Boolean(boundary.compareDocumentPosition(activeEl) & positionFlag);
}

export function isEditableOutsideTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  const field = target.closest('input, textarea, [contenteditable]');
  if (!field || field.closest('[inert]')) return false;
  if (field instanceof HTMLInputElement) {
    return !field.matches(':disabled') && !field.readOnly && !NON_TEXT_INPUT_TYPES.has(field.type.toLowerCase());
  }
  if (field instanceof HTMLTextAreaElement) {
    return !field.matches(':disabled') && !field.readOnly;
  }
  if (field instanceof HTMLElement) {
    const editable = field.getAttribute('contenteditable')?.toLowerCase();
    return editable === '' || editable === 'true' || editable === 'plaintext-only';
  }
  return false;
}

export function createOutsideInteractionSwallower() {
  let cleanup: (() => void) | undefined;
  const clear = () => {
    cleanup?.();
    cleanup = undefined;
  };
  const swallow = (originTarget?: EventTarget | null, scopeNode?: Node | null) => {
    clear();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const originControl = originTarget instanceof Element
      ? originTarget.closest(INTERACTIVE_CONTROL_SELECTOR)
      : null;
    const matchesOrigin = (target: EventTarget | null) => {
      if (!originTarget) return true;
      if (target === originTarget) return true;
      if (!(target instanceof Node) || !(originTarget instanceof Node)) return false;
      return target.contains(originTarget) || Boolean(originControl && originControl.contains(target));
    };
    const stop = (ev: Event) => {
      if ((scopeNode && !scopeNode.isConnected) || !matchesOrigin(ev.target)) {
        clear();
        return;
      }
      ev.preventDefault();
      ev.stopPropagation();
      if (ev.type === 'click' || ev.type === 'auxclick' || ev.type === 'contextmenu') clear();
    };
    const onPointerUp = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(clear, 0);
    };
    document.addEventListener('mousedown', stop, true);
    document.addEventListener('mouseup', stop, true);
    document.addEventListener('click', stop, true);
    document.addEventListener('auxclick', stop, true);
    document.addEventListener('contextmenu', stop, true);
    document.addEventListener('pointerup', onPointerUp, true);
    document.addEventListener('pointercancel', onPointerUp, true);
    document.addEventListener('pointerdown', clear, true);
    window.addEventListener('keydown', clear, true);
    window.addEventListener('blur', clear);
    timer = window.setTimeout(clear, 400);
    cleanup = () => {
      window.clearTimeout(timer);
      document.removeEventListener('mousedown', stop, true);
      document.removeEventListener('mouseup', stop, true);
      document.removeEventListener('click', stop, true);
      document.removeEventListener('auxclick', stop, true);
      document.removeEventListener('contextmenu', stop, true);
      document.removeEventListener('pointerup', onPointerUp, true);
      document.removeEventListener('pointercancel', onPointerUp, true);
      document.removeEventListener('pointerdown', clear, true);
      window.removeEventListener('keydown', clear, true);
      window.removeEventListener('blur', clear);
    };
  };
  return { swallow, clear };
}

const panelOutsideSwallower = createOutsideInteractionSwallower();

export function restorePanelFocus(trigger: HTMLElement | null) {
  if (trigger?.isConnected && !trigger.closest('[inert], [hidden]')
    && getComputedStyle(trigger).visibility !== 'hidden' && getComputedStyle(trigger).display !== 'none') {
    trigger.focus({ preventScroll: true });
    return;
  }
  const source = document.querySelector<HTMLTextAreaElement>('.source-input');
  if (source?.isConnected && !source.closest('[inert], [hidden]')
    && getComputedStyle(source).visibility !== 'hidden' && getComputedStyle(source).display !== 'none') {
    source.focus({ preventScroll: true });
  }
}

export function panelHorizontalPosition(anchorLeft: number, width: number, visibleLeft: number, visibleWidth: number) {
  const maxWidth = Math.min(width, visibleWidth - 16);
  return { left: Math.max(visibleLeft + 8, Math.min(anchorLeft, visibleLeft + visibleWidth - maxWidth - 8)), maxWidth };
}

export function FloatingPanel({ anchor, returnFocus = anchor, onRestoreFocus, onClose, id, label, role, width, side, align = 'start', swallowOutside = false, children, className = '', dismissOnSettingsScroll = false, suspended = false }: {
  anchor: RefObject<HTMLElement | null>; returnFocus?: RefObject<HTMLElement | null>; onRestoreFocus?: () => void; onClose: () => void; id?: string; label?: string;
  role: 'dialog' | 'menu' | 'tooltip'; width: number; side: 'top' | 'bottom'; align?: 'start' | 'center' | 'end'; swallowOutside?: boolean; children: ReactNode; className?: string; dismissOnSettingsScroll?: boolean; suspended?: boolean;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const restoreCallback = useRef(onRestoreFocus);
  restoreCallback.current = onRestoreFocus;
  const suspendedRef = useRef(suspended);
  suspendedRef.current = suspended;
  const [position, setPosition] = useState<{ left: number; top: number; maxWidth: number; maxHeight?: number; side: 'top' | 'bottom'; originX: number }>({ left: 8, top: 8, maxWidth: width, side, originX: 0 });

  useLayoutEffect(() => {
    const element = panel.current;
    const trigger = anchor.current;
    if (!element || !trigger) return;
    function place() {
      const rect = trigger!.getBoundingClientRect();
      const box = element!.getBoundingClientRect();
      const height = element!.offsetHeight || box.height;
      const boxWidth = element!.offsetWidth || box.width;
      const viewport = document.querySelector<HTMLElement>('.translation-shell');
      const visibleLeft = Number(viewport?.dataset.viewportLeft ?? 0);
      const visibleWidth = Number(viewport?.dataset.viewportWidth ?? innerWidth);
      const spaceAbove = Math.max(0, rect.top - 6 - 8);
      const spaceBelow = Math.max(0, innerHeight - 8 - (rect.bottom + 6));
      const resolvedSide: 'top' | 'bottom' = side === 'top'
        ? (height <= spaceAbove || spaceAbove >= spaceBelow ? 'top' : 'bottom')
        : (height <= spaceBelow || spaceBelow >= spaceAbove ? 'bottom' : 'top');
      const availableHeight = resolvedSide === 'top' ? spaceAbove : spaceBelow;
      const maxHeight = role === 'dialog' && innerHeight > 0
        ? Math.max(72, Math.min(Math.floor(availableHeight), innerHeight - 16))
        : undefined;
      const effectiveHeight = maxHeight !== undefined ? Math.min(height, maxHeight) : height;
      const desired = resolvedSide === 'top' ? rect.top - effectiveHeight - 6 : rect.bottom + 6;
      const measuredWidth = role === 'tooltip' && boxWidth > 0 ? Math.min(width, Math.ceil(boxWidth)) : width;
      const desiredLeft = align === 'center'
        ? rect.left + rect.width / 2 - measuredWidth / 2
        : align === 'end'
          ? rect.right - measuredWidth
          : rect.left;
      const horizontal = panelHorizontalPosition(desiredLeft, measuredWidth, visibleLeft, visibleWidth);
      const anchorPoint = align === 'start' ? rect.left : rect.left + rect.width / 2;
      const originX = Math.max(0, Math.min(measuredWidth, anchorPoint - horizontal.left));
      const next = {
        left: horizontal.left,
        maxWidth: Math.min(width, visibleWidth - 16),
        maxHeight,
        top: Math.max(8, Math.min(desired, innerHeight - effectiveHeight - 8)),
        side: resolvedSide,
        originX,
      };
      setPosition((current) => (
        current.left === next.left
        && current.top === next.top
        && current.maxWidth === next.maxWidth
        && current.maxHeight === next.maxHeight
        && current.side === next.side
        && current.originX === next.originX
          ? current
          : next
      ));
    }
    const observer = new ResizeObserver(place);
    observer.observe(element);
    place();
    if (role !== 'tooltip') {
      suppressHover();
      panelOutsideSwallower.clear();
      cancelAnimationFrame(pendingOutsideFocusFrame);
      pendingOutsideFocusFrame = 0;
      (element.querySelector<HTMLElement>('input') ?? element.querySelector<HTMLElement>('[data-active=true]') ?? element.querySelector<HTMLElement>('button:not(:disabled)'))?.focus({ preventScroll: true });
    }
    const outside = (event: PointerEvent) => {
      if (suspendedRef.current) return;
      if (event.target instanceof Node && !element.contains(event.target) && !trigger.contains(event.target)) {
        const clickedEditable = isEditableOutsideTarget(event.target);
        if (swallowOutside && event.button !== 2 && !clickedEditable) {
          event.preventDefault();
          event.stopPropagation();
          panelOutsideSwallower.swallow(event.target, trigger.closest('.app-surface') ?? trigger);
        }
        const target = returnFocus.current;
        const customRestore = restoreCallback.current;
        close.current();
        if (role !== 'tooltip' && !clickedEditable) {
          cancelAnimationFrame(pendingOutsideFocusFrame);
          pendingOutsideFocusFrame = requestAnimationFrame(() => {
            pendingOutsideFocusFrame = 0;
            if (document.hasFocus() && document.activeElement === document.body) {
              if (customRestore) customRestore();
              else restorePanelFocus(target);
            }
          });
        }
      }
    };
    const onEscape = (event: KeyboardEvent) => {
      if (suspendedRef.current || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) {
        if (role === 'tooltip') close.current();
        else restoreFocus();
      }
    };
    const openSize = { width: innerWidth, height: innerHeight };
    const dismiss = () => close.current();
    const dismissOnResize = () => {
      if (innerWidth === openSize.width && innerHeight === openSize.height) return;
      close.current();
    };
    const settingsScroll = dismissOnSettingsScroll ? trigger.closest('.settings-content') : null;
    const dismissForScroll = () => {
      const ownedFocus = element.contains(document.activeElement);
      dismiss();
      if (ownedFocus) restorePanelFocus(trigger);
    };
    settingsScroll?.addEventListener('scroll', dismissForScroll, { passive: true });
    document.addEventListener('pointerdown', outside, true);
    window.addEventListener('keydown', onEscape, true);
    window.addEventListener('blur', dismiss);
    window.addEventListener('resize', dismissOnResize);
    window.addEventListener('nami:window-moved', dismiss);
    return () => {
      if (role !== 'tooltip') suppressHover();
      observer.disconnect();
      settingsScroll?.removeEventListener('scroll', dismissForScroll);
      document.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('keydown', onEscape, true);
      window.removeEventListener('blur', dismiss);
      window.removeEventListener('resize', dismissOnResize);
      window.removeEventListener('nami:window-moved', dismiss);
    };
  }, [anchor, side, align, swallowOutside, width, role, dismissOnSettingsScroll]);

  function restoreFocus() {
    close.current();
    if (restoreCallback.current) restoreCallback.current();
    else restorePanelFocus(returnFocus.current);
  }

  return createPortal(<div ref={panel} id={id} role={role} aria-label={label} tabIndex={-1} data-side={position.side} data-suspended={suspended || undefined} inert={suspended || undefined} className={`floating-panel ${className}`}
    style={{ left: position.left, top: position.top, maxWidth: position.maxWidth, maxHeight: position.maxHeight, width: role === 'tooltip' ? 'max-content' : width, '--panel-origin-x': `${Math.round(position.originX)}px` } as CSSProperties}
    onMouseDown={(event) => {
      const target = event.target;
      if (target instanceof Element && !target.closest('input, textarea, select, button:not(:disabled), a[href]')) {
        event.preventDefault();
      }
    }}
    onKeyDown={(event) => {
      if (event.nativeEvent.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); restoreFocus(); }
      if (event.key === 'Tab') {
        if (role === 'dialog' && panel.current && !isTabLeavingDialog(panel.current, event.shiftKey)) return;
        if (!dismissOnSettingsScroll) event.preventDefault();
        restoreFocus();
      }
    }}>{children}</div>, document.body);
}
