import { invoke, isTauri } from '@tauri-apps/api/core';

const DRAG_REGION_ATTR = 'data-tauri-drag-region';
export const WINDOW_MOVE_SETTLE_MS = 90;
export const WINDOW_DRAG_THRESHOLD_PX = 3;

const CLICKABLE_TAGS = new Set([
  'A',
  'BUTTON',
  'INPUT',
  'SELECT',
  'TEXTAREA',
  'LABEL',
  'SUMMARY',
]);

const INTERACTIVE_ROLES = new Set([
  'button',
  'link',
  'menuitem',
  'tab',
  'checkbox',
  'radio',
  'switch',
  'option',
]);

const MODIFIER_KEYS = new Set(['Shift', 'Control', 'Alt', 'Meta', 'CapsLock']);

type WindowMoveListener = (moving: boolean, target: EventTarget | null) => void;

const listeners = new Set<WindowMoveListener>();
let active = false;
let dragPress = false;
let lastMoveAt = 0;
let hoverInactive = false;
let lastPointerPos: { x: number; y: number } | null = null;
let suppressedAtPos: { x: number; y: number } | null = null;
let hoveredButton: HTMLElement | null = null;
let pendingWindowDrag: { x: number; y: number } | null = null;
let installedCount = 0;
let teardownListeners: (() => void) | null = null;

function isClickableElement(element: HTMLElement): boolean {
  const role = element.getAttribute('role');
  return CLICKABLE_TAGS.has(element.tagName)
    || (element.hasAttribute('contenteditable') && element.getAttribute('contenteditable') !== 'false')
    || (element.hasAttribute('tabindex') && element.getAttribute('tabindex') !== '-1')
    || (role !== null && INTERACTIVE_ROLES.has(role));
}

export function isDragRegionEvent(event: Event): boolean {
  const path = typeof event.composedPath === 'function' ? event.composedPath() : [];
  const chain: EventTarget[] = path.length > 0
    ? path
    : (() => {
      const nodes: EventTarget[] = [];
      let current = event.target as Node | null;
      while (current) {
        nodes.push(current);
        current = current.parentNode;
      }
      return nodes;
    })();
  const firstElement = chain.find((node): node is HTMLElement => node instanceof HTMLElement) ?? null;
  for (const node of chain) {
    if (!(node instanceof HTMLElement)) continue;
    const attr = node.getAttribute(DRAG_REGION_ATTR);
    if (isClickableElement(node) && attr === null) return false;
    if (attr === null) continue;
    if (attr === 'false') return false;
    if (attr === 'deep') return true;
    if (attr === '' || attr === 'true') return node === firstElement;
  }
  return false;
}

function syncAttribute() {
  if (typeof document === 'undefined') return;
  const { dataset } = document.documentElement;
  if (active) {
    if (dataset.windowMoving !== 'true') {
      dataset.windowMoving = 'true';
    }
  } else if ('windowMoving' in dataset) {
    delete dataset.windowMoving;
  }
}

function syncHoverInactive() {
  if (typeof document === 'undefined') return;
  const { dataset } = document.documentElement;
  if (hoverInactive) {
    if (dataset.hoverInactive !== 'true') {
      dataset.hoverInactive = 'true';
    }
  } else if ('hoverInactive' in dataset) {
    delete dataset.hoverInactive;
  }
}

function setFocusModality(mode: 'pointer' | null) {
  if (typeof document === 'undefined') return;
  const { dataset } = document.documentElement;
  if (mode === 'pointer') {
    if (dataset.focusModality !== 'pointer') {
      dataset.focusModality = 'pointer';
    }
  } else if ('focusModality' in dataset) {
    delete dataset.focusModality;
  }
}

function resolveHoveredButton(target: EventTarget | null): HTMLElement | null {
  if (!(target instanceof Element)) return null;
  const button = target.closest<HTMLElement>('button');
  if (!button) return null;
  if (button.hasAttribute('disabled') || button.getAttribute('aria-disabled') === 'true' || button.hidden) return null;
  if (button.closest('[inert], [hidden]')) return null;
  return button;
}

function setHoveredButton(next: HTMLElement | null) {
  if (hoveredButton === next) return;
  if (hoveredButton) {
    delete hoveredButton.dataset.hovered;
  }
  hoveredButton = next;
  if (hoveredButton) {
    hoveredButton.dataset.hovered = 'true';
  }
}

export function suppressHover() {
  setHoveredButton(null);
  suppressedAtPos = lastPointerPos ? { ...lastPointerPos } : null;
  if (!hoverInactive) {
    hoverInactive = true;
    syncHoverInactive();
  }
}

function enterMoving(moved: boolean) {
  setHoveredButton(null);
  lastMoveAt = performance.now();
  const changed = !active;
  dragPress = !moved;
  active = true;
  if (changed) {
    syncAttribute();
    listeners.forEach((listener) => listener(true, null));
  }
}

function leaveMoving(target: EventTarget | null) {
  dragPress = false;
  if (!active) return;
  active = false;
  syncAttribute();
  listeners.forEach((listener) => listener(false, target));
}

export function isWindowMoving(): boolean {
  return active;
}

export function isWindowHoverSuppressed(event?: Event): boolean {
  if (event instanceof MouseEvent && event.buttons !== 0) return true;
  if (dragPress) return true;
  return active && (performance.now() - lastMoveAt) < WINDOW_MOVE_SETTLE_MS;
}

export function subscribeWindowMove(listener: WindowMoveListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function getLastPointerPosition(): { x: number; y: number } | null {
  return lastPointerPos ? { x: lastPointerPos.x, y: lastPointerPos.y } : null;
}

export function resetWindowMoveGuard() {
  active = false;
  dragPress = false;
  lastMoveAt = 0;
  hoverInactive = false;
  lastPointerPos = null;
  suppressedAtPos = null;
  pendingWindowDrag = null;
  setHoveredButton(null);
  syncAttribute();
  syncHoverInactive();
  setFocusModality(null);
}

export function installWindowMoveGuard(): () => void {
  installedCount += 1;
  if (installedCount === 1) {
    const onWindowMotion = () => {
      enterMoving(true);
    };

    const isPrimaryDragRegionPress = (event: MouseEvent) =>
      isTauri() && event.button === 0 && event.detail === 1 && isDragRegionEvent(event);

    const onDown = (event: MouseEvent) => {
      setFocusModality('pointer');
      if (Number.isFinite(event.clientX) && Number.isFinite(event.clientY)) {
        lastPointerPos = { x: event.clientX, y: event.clientY };
      }
      if (event.type === 'mousedown') {
        pendingWindowDrag = isPrimaryDragRegionPress(event)
          ? { x: event.clientX, y: event.clientY }
          : null;
      }
      if (event.button === 0 && event.detail <= 2 && isDragRegionEvent(event)) {
        enterMoving(false);
      } else {
        leaveMoving(null);
      }
    };

    const onDragRegionBubbleDown = (event: MouseEvent) => {
      if (isPrimaryDragRegionPress(event)) {
        event.preventDefault();
        event.stopPropagation();
      }
    };

    const onClick = (event: MouseEvent) => {
      if (!isDragRegionEvent(event)) {
        leaveMoving(null);
      }
    };

    const onUp = () => {
      pendingWindowDrag = null;
      if (dragPress) {
        leaveMoving(null);
      }
    };

    const onMove = (event: MouseEvent) => {
      if (typeof PointerEvent !== 'undefined' && event instanceof PointerEvent && event.pointerType === 'touch') return;
      if (pendingWindowDrag !== null) {
        if ((event.buttons & 1) === 0) {
          pendingWindowDrag = null;
        } else if (Math.hypot(event.clientX - pendingWindowDrag.x, event.clientY - pendingWindowDrag.y) >= WINDOW_DRAG_THRESHOLD_PX) {
          pendingWindowDrag = null;
          enterMoving(true);
          void invoke('window_start_drag').catch(() => {});
        }
      }
      const prevPointerPos = lastPointerPos;
      const insideViewport = Number.isFinite(event.clientX) && Number.isFinite(event.clientY)
        && event.clientX >= 0 && event.clientY >= 0
        && event.clientX <= window.innerWidth && event.clientY <= window.innerHeight;
      if (insideViewport) {
        lastPointerPos = { x: event.clientX, y: event.clientY };
      }
      if (hoverInactive && event.buttons === 0 && insideViewport) {
        const movedSinceSuppress = !suppressedAtPos
          || event.clientX !== suppressedAtPos.x
          || event.clientY !== suppressedAtPos.y;
        if (movedSinceSuppress) {
          hoverInactive = false;
          suppressedAtPos = null;
          syncHoverInactive();
        }
      }
      if (active || dragPress) {
        if (event.buttons !== 0) {
          lastMoveAt = performance.now();
          setHoveredButton(null);
          return;
        }
        if (active && !dragPress && prevPointerPos !== null
          && event.clientX === prevPointerPos.x && event.clientY === prevPointerPos.y) {
          setHoveredButton(null);
          return;
        }
        leaveMoving(event.target);
      }
      setHoveredButton(
        !hoverInactive && event.buttons === 0 && insideViewport
          ? resolveHoveredButton(event.target)
          : null,
      );
    };

    const onBlur = () => {
      dragPress = false;
      pendingWindowDrag = null;
      suppressHover();
    };

    const onVisibilityChange = () => {
      if (document.visibilityState === 'hidden') {
        pendingWindowDrag = null;
        suppressHover();
      }
    };

    let dispatchingHoverReset = false;
    const onHoverReset = (event: Event) => {
      pendingWindowDrag = null;
      suppressHover();
      if (event.type !== 'nami:hover-reset' && !dispatchingHoverReset) {
        dispatchingHoverReset = true;
        try {
          window.dispatchEvent(new Event('nami:hover-reset'));
        } finally {
          dispatchingHoverReset = false;
        }
      }
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.isComposing && event.keyCode !== 229 && (event.key === 'Home' || event.key === 'End')) {
        event.preventDefault();
        event.stopPropagation();
        return;
      }
      if (!MODIFIER_KEYS.has(event.key)) {
        setHoveredButton(null);
        setFocusModality(null);
      }
    };

    window.addEventListener('nami:window-moving', onWindowMotion);
    window.addEventListener('nami:window-moved', onWindowMotion);
    window.addEventListener('nami:window-resized', onWindowMotion);
    window.addEventListener('nami:hover-reset', onHoverReset);
    window.addEventListener('resize', onWindowMotion);
    window.addEventListener('blur', onBlur);
    window.addEventListener('keydown', onKeyDown, true);
    document.addEventListener('mouseleave', onHoverReset);
    document.addEventListener('pointercancel', onHoverReset, true);
    document.addEventListener('visibilitychange', onVisibilityChange);
    document.addEventListener('pointerdown', onDown, true);
    document.addEventListener('mousedown', onDown, true);
    document.documentElement.addEventListener('mousedown', onDragRegionBubbleDown);
    document.addEventListener('click', onClick, true);
    document.addEventListener('pointerup', onUp, true);
    document.addEventListener('mouseup', onUp, true);
    document.addEventListener('pointermove', onMove, true);
    document.addEventListener('mousemove', onMove, true);

    teardownListeners = () => {
      window.removeEventListener('nami:window-moving', onWindowMotion);
      window.removeEventListener('nami:window-moved', onWindowMotion);
      window.removeEventListener('nami:window-resized', onWindowMotion);
      window.removeEventListener('nami:hover-reset', onHoverReset);
      window.removeEventListener('resize', onWindowMotion);
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('keydown', onKeyDown, true);
      document.removeEventListener('mouseleave', onHoverReset);
      document.removeEventListener('pointercancel', onHoverReset, true);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      document.removeEventListener('pointerdown', onDown, true);
      document.removeEventListener('mousedown', onDown, true);
      document.documentElement.removeEventListener('mousedown', onDragRegionBubbleDown);
      document.removeEventListener('click', onClick, true);
      document.removeEventListener('pointerup', onUp, true);
      document.removeEventListener('mouseup', onUp, true);
      document.removeEventListener('pointermove', onMove, true);
      document.removeEventListener('mousemove', onMove, true);
    };
  }

  return () => {
    installedCount = Math.max(0, installedCount - 1);
    if (installedCount === 0) {
      teardownListeners?.();
      teardownListeners = null;
      resetWindowMoveGuard();
    }
  };
}
