import type { KeyboardEvent } from 'react';

export function handleTablistKeyDown<T extends string>(
  event: KeyboardEvent<HTMLElement>,
  tabs: readonly T[],
  activeTab: T,
  onSelect: (tab: T) => void,
) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.nativeEvent.isComposing || event.keyCode === 229) return;
  const focusedTab = (document.activeElement as HTMLElement | null)?.dataset.tab as T | undefined;
  const currentIndex = Math.max(0, tabs.indexOf(focusedTab && tabs.includes(focusedTab) ? focusedTab : activeTab));
  let nextIndex = -1;
  if (event.key === 'ArrowRight') nextIndex = (currentIndex + 1) % tabs.length;
  else if (event.key === 'ArrowLeft') nextIndex = (currentIndex - 1 + tabs.length) % tabs.length;
  else if (event.key === 'Home') nextIndex = 0;
  else if (event.key === 'End') nextIndex = tabs.length - 1;
  if (nextIndex < 0) return;
  event.preventDefault();
  event.stopPropagation();
  const nextTab = tabs[nextIndex];
  onSelect(nextTab);
  event.currentTarget.querySelector<HTMLButtonElement>(`[data-tab="${nextTab}"]`)?.focus({ preventScroll: true });
}
