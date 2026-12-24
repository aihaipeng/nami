import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { createPortal } from 'react-dom';
import { isWindowHoverSuppressed, subscribeWindowMove } from './windowMoveGuard';

type TooltipTarget = {
  element: HTMLElement;
  text: string;
  container: HTMLElement;
};

type TooltipLayout = {
  left: number;
  top: number;
  side: 'top' | 'bottom';
  arrowX: number;
  ready: boolean;
};

const EDGE_MARGIN = 8;
const GAP = 7;

const mountedHosts = new Set<symbol>();
let currentOwner: symbol | null = null;
const hostSubscribers = new Set<() => void>();

function notifyHostChange() {
  hostSubscribers.forEach((listener) => listener());
}

function resolveTooltipButton(node: EventTarget | null): HTMLElement | null {
  if (!(node instanceof Element)) return null;
  const element = node.closest<HTMLElement>('[data-tooltip]');
  if (!element) return null;
  if ((element instanceof HTMLButtonElement && element.disabled) || element.closest('button:disabled')) return null;
  if (element.getAttribute('aria-disabled') === 'true' || element.hidden) return null;
  if (element.closest('[inert], [hidden]')) return null;
  if (element.dataset.tooltipOverflow === 'true' && element.scrollWidth <= element.clientWidth + 1) return null;
  const popover = document.querySelector('.record-context-menu, .history-shortcuts-panel:not([data-closing=true]), .language-popover');
  if (popover && !popover.contains(element)) return null;
  const text = element.dataset.tooltip?.trim();
  return text ? element : null;
}

function tooltipContainer(element: HTMLElement): HTMLElement {
  return element.closest<HTMLElement>('dialog[open]') ?? document.body;
}

function fixedContainingBlockOffset(container: HTMLElement): { left: number; top: number } {
  if (container === document.body) return { left: 0, top: 0 };
  let node: HTMLElement | null = container;
  while (node && node !== document.body && node !== document.documentElement) {
    const style = getComputedStyle(node);
    const backdrop = style.backdropFilter || style.getPropertyValue('-webkit-backdrop-filter');
    if (
      (style.transform && style.transform !== 'none')
      || (style.filter && style.filter !== 'none')
      || (backdrop && backdrop !== 'none')
      || (style.perspective && style.perspective !== 'none')
      || (style.willChange && /\b(transform|filter|backdrop-filter|perspective)\b/.test(style.willChange))
    ) {
      const rect = node.getBoundingClientRect();
      return {
        left: rect.left + (Number.parseFloat(style.borderLeftWidth) || 0),
        top: rect.top + (Number.parseFloat(style.borderTopWidth) || 0),
      };
    }
    node = node.parentElement;
  }
  return { left: 0, top: 0 };
}

export function ActionTooltipHost() {
  const token = useRef(Symbol('action-tooltip-host'));
  const [owner, setOwner] = useState(false);

  useEffect(() => {
    const id = token.current;
    mountedHosts.add(id);
    if (currentOwner === null) currentOwner = id;
    const sync = () => setOwner(currentOwner === id);
    hostSubscribers.add(sync);
    notifyHostChange();
    return () => {
      hostSubscribers.delete(sync);
      mountedHosts.delete(id);
      if (currentOwner === id) {
        currentOwner = mountedHosts.values().next().value ?? null;
        notifyHostChange();
      }
    };
  }, []);

  return owner ? <ActionTooltipPortal /> : null;
}

function ActionTooltipPortal() {
  const tooltipId = useId();
  const tipRef = useRef<HTMLDivElement>(null);
  const activeRef = useRef<HTMLElement | null>(null);
  const [target, setTarget] = useState<TooltipTarget | null>(null);
  const [layout, setLayout] = useState<TooltipLayout>({ left: EDGE_MARGIN, top: EDGE_MARGIN, side: 'top', arrowX: 16, ready: false });

  useEffect(() => {
    function clear() {
      if (activeRef.current === null) return;
      activeRef.current = null;
      setTarget(null);
    }

    function show(button: HTMLElement) {
      const text = button.dataset.tooltip?.trim();
      if (!text) {
        clear();
        return;
      }
      const container = tooltipContainer(button);
      if (activeRef.current === button) {
        setTarget((current) => (current && current.element === button && current.text === text && current.container === container
          ? current
          : { element: button, text, container }));
        return;
      }
      activeRef.current = button;
      setLayout({ left: EDGE_MARGIN, top: EDGE_MARGIN, side: 'top', arrowX: 16, ready: false });
      setTarget({ element: button, text, container });
    }

    function handleOver(event: Event) {
      if (typeof PointerEvent !== 'undefined' && event instanceof PointerEvent && event.pointerType === 'touch') return;
      if (isWindowHoverSuppressed(event)) return;
      const button = resolveTooltipButton(event.target);
      if (!button) return;
      show(button);
    }

    function handleOut(event: MouseEvent) {
      const current = activeRef.current;
      if (!current) return;
      const related = event.relatedTarget;
      if (related instanceof Node && current.contains(related)) return;
      if (isWindowHoverSuppressed(event)) {
        clear();
        return;
      }
      const next = resolveTooltipButton(related);
      if (next) show(next);
      else clear();
    }

    function handleLeaveDocument() {
      clear();
    }

    function handleKeyDown() {
      clear();
    }

    function handleVisibilityChange() {
      if (document.hidden) clear();
    }

    const unsubscribeMove = subscribeWindowMove((moving, eventTarget) => {
      if (moving) {
        clear();
        return;
      }
      const button = resolveTooltipButton(eventTarget);
      if (button && button.isConnected) show(button);
    });

    document.addEventListener('pointerover', handleOver, true);
    document.addEventListener('mouseover', handleOver, true);
    document.addEventListener('pointerout', handleOut, true);
    document.addEventListener('mouseout', handleOut, true);
    document.addEventListener('pointerdown', clear, true);
    document.addEventListener('mousedown', clear, true);
    document.addEventListener('click', clear, true);
    document.addEventListener('mouseleave', handleLeaveDocument);
    document.addEventListener('visibilitychange', handleVisibilityChange);
    window.addEventListener('scroll', clear, true);
    window.addEventListener('wheel', clear, { passive: true, capture: true });
    window.addEventListener('keydown', handleKeyDown, true);
    window.addEventListener('blur', clear);
    window.addEventListener('resize', clear);
    window.addEventListener('nami:window-moving', clear);
    window.addEventListener('nami:window-moved', clear);
    window.addEventListener('nami:window-resized', clear);
    window.addEventListener('nami:hover-reset', clear);

    return () => {
      unsubscribeMove();
      document.removeEventListener('pointerover', handleOver, true);
      document.removeEventListener('mouseover', handleOver, true);
      document.removeEventListener('pointerout', handleOut, true);
      document.removeEventListener('mouseout', handleOut, true);
      document.removeEventListener('pointerdown', clear, true);
      document.removeEventListener('mousedown', clear, true);
      document.removeEventListener('click', clear, true);
      document.removeEventListener('mouseleave', handleLeaveDocument);
      document.removeEventListener('visibilitychange', handleVisibilityChange);
      window.removeEventListener('scroll', clear, true);
      window.removeEventListener('wheel', clear, true);
      window.removeEventListener('keydown', handleKeyDown, true);
      window.removeEventListener('blur', clear);
      window.removeEventListener('resize', clear);
      window.removeEventListener('nami:window-moving', clear);
      window.removeEventListener('nami:window-moved', clear);
      window.removeEventListener('nami:window-resized', clear);
      window.removeEventListener('nami:hover-reset', clear);
    };
  }, []);

  useEffect(() => {
    const element = target?.element;
    if (!element) return;
    if (!element.isConnected) {
      activeRef.current = null;
      setTarget(null);
      return;
    }
    const sync = () => {
      if (!element.isConnected || !resolveTooltipButton(element)) {
        activeRef.current = null;
        setTarget(null);
        return;
      }
      const text = element.dataset.tooltip?.trim() ?? '';
      if (!text) {
        activeRef.current = null;
        setTarget(null);
        return;
      }
      setTarget((current) => (current && current.element === element && current.text === text ? current : { element, text, container: tooltipContainer(element) }));
    };
    const observer = new MutationObserver(sync);
    observer.observe(element, { attributes: true, attributeFilter: ['data-tooltip', 'disabled', 'aria-disabled', 'hidden'] });
    const removalObserver = new MutationObserver(() => {
      if (!element.isConnected || !resolveTooltipButton(element)) {
        activeRef.current = null;
        setTarget(null);
      }
    });
    // Observe only the ancestor chain (no whole-document subtree) plus direct container children for popovers/modals.
    let node: HTMLElement | null = element.parentElement;
    while (node) {
      removalObserver.observe(node, { childList: true, attributes: true, attributeFilter: ['inert', 'hidden'] });
      if (node === target.container) break;
      node = node.parentElement;
    }
    if (target.container !== element.parentElement) {
      removalObserver.observe(target.container, { childList: true });
    }
    return () => {
      observer.disconnect();
      removalObserver.disconnect();
    };
  }, [target?.element, target?.container]);

  useLayoutEffect(() => {
    const tip = tipRef.current;
    const element = target?.element;
    if (!tip || !element || !element.isConnected) return;

    function place() {
      if (!tip || !element || !element.isConnected) return;
      const anchor = element.getBoundingClientRect();
      const prevLeft = tip.style.left;
      tip.style.left = `${EDGE_MARGIN}px`;
      const box = tip.getBoundingClientRect();
      const tipWidth = tip.offsetWidth || box.width;
      const tipHeight = tip.offsetHeight || box.height;
      tip.style.left = prevLeft;
      const shell = document.querySelector<HTMLElement>('.translation-shell');
      const visibleLeft = Number(shell?.dataset.viewportLeft ?? 0);
      const viewportWidth = Number(shell?.dataset.viewportWidth ?? (window.innerWidth || document.documentElement.clientWidth || 1024));
      const viewportHeight = window.innerHeight || document.documentElement.clientHeight || 768;

      const above = anchor.top - tipHeight - GAP;
      const below = anchor.bottom + GAP;
      const preferBottom = element.dataset.tooltipSide === 'bottom';
      const fitsAbove = above >= EDGE_MARGIN;
      const fitsBelow = below + tipHeight <= viewportHeight - EDGE_MARGIN;
      const side: 'top' | 'bottom' = preferBottom
        ? (fitsBelow || !fitsAbove ? 'bottom' : 'top')
        : (fitsAbove || !fitsBelow ? 'top' : 'bottom');
      const rawTop = side === 'top' ? above : below;
      const top = Math.max(EDGE_MARGIN, Math.min(rawTop, viewportHeight - tipHeight - EDGE_MARGIN));

      const anchorCenterX = anchor.left + anchor.width / 2;
      const minLeft = visibleLeft + EDGE_MARGIN;
      const maxLeft = Math.max(minLeft, visibleLeft + viewportWidth - tipWidth - EDGE_MARGIN);
      const left = Math.max(minLeft, Math.min(anchorCenterX - tipWidth / 2, maxLeft));
      const arrowPadding = Math.min(11, Math.max(6, tipWidth / 2));
      const arrowX = Math.max(arrowPadding, Math.min(tipWidth - arrowPadding, anchorCenterX - left));

      const offset = fixedContainingBlockOffset(target.container);
      const nextLeft = left - offset.left;
      const nextTop = top - offset.top;
      setLayout((current) => (
        current.ready
        && Math.abs(current.left - nextLeft) < 0.5
        && Math.abs(current.top - nextTop) < 0.5
        && current.side === side
        && Math.abs(current.arrowX - arrowX) < 0.5
          ? current
          : { left: nextLeft, top: nextTop, side, arrowX, ready: true }
      ));
    }

    place();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(place);
    observer.observe(tip);
    return () => observer.disconnect();
  }, [target]);

  if (!target || !target.element.isConnected) return null;

  const forceSingleLine = Boolean(target.element.closest('.clipboard-detail, .clipboard-detail-slot'));
  const rawLines = target.text.split('\n').map((line) => line.trim()).filter(Boolean);
  const lines = forceSingleLine ? [rawLines.join(' ')] : rawLines;
  const multiline = lines.length > 1;
  const style = {
    left: `${layout.left}px`,
    top: `${layout.top}px`,
    '--tooltip-arrow-x': `${layout.arrowX}px`,
  } as CSSProperties;

  return createPortal(
    <div
      ref={tipRef}
      id={tooltipId}
      role="tooltip"
      className="action-tooltip"
      data-side={layout.side}
      data-multiline={multiline || undefined}
      data-ready={layout.ready || undefined}
      style={style}
    >
      {multiline
        ? <span className="action-tooltip-lines">
          <span className="action-tooltip-title">{lines[0]}</span>
          {lines.slice(1).map((line, index) => <span className="action-tooltip-desc" key={index}>{line}</span>)}
        </span>
        : <span className="action-tooltip-text">{lines[0]}</span>}
    </div>,
    target.container,
  );
}
