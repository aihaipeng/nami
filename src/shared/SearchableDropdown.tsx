import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react';
import { Check, ChevronDown, ChevronsUpDown, Search } from 'lucide-react';
import { FloatingPanel, restorePanelFocus } from './FloatingPanel';
import { normalizeSearchText } from './runtimeLanguages';
import type { Translate } from './i18n';

function nextWrappedIndex(current: number, step: 1 | -1, length: number): number {
  if (current < 0) return step > 0 ? 0 : length - 1;
  return (current + step + length) % length;
}

export function SearchableDropdown({ value, onChange, label, items, t, side = 'top', align = 'start', swallowOutside = false, open, onOpenChange, searchable = true, id: triggerId, capsule = false, settings = false, menuWidth = 200, hiddenTrigger = false, disabled = false, description, valueLabel, iconTrigger, triggerTitle, triggerClassName, selectFocusTarget, onRestoreFocus, triggerTabIndex, preventTriggerMouseFocus = false, showTooltip = true }: {
  value: string; onChange: (value: string) => void; label: string; items: readonly { code: string; name: string; hint?: string; searchText?: string; icon?: string; monochrome?: boolean; leading?: ReactNode }[];
  t: Translate; side?: 'top' | 'bottom'; align?: 'start' | 'center' | 'end'; swallowOutside?: boolean; open: boolean; onOpenChange: (open: boolean) => void; searchable?: boolean; id?: string; capsule?: boolean; settings?: boolean; menuWidth?: number;
  hiddenTrigger?: boolean; disabled?: boolean; description?: string; valueLabel?: string; iconTrigger?: ReactNode; triggerTitle?: string; triggerClassName?: string; selectFocusTarget?: RefObject<HTMLElement | null>; onRestoreFocus?: () => void; triggerTabIndex?: number; preventTriggerMouseFocus?: boolean; showTooltip?: boolean;
}) {
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(value);
  const [scrollable, setScrollable] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const pointer = useRef<{ x: number; y: number } | null>(null);
  const scrollActiveIntoView = useRef(true);
  const id = useId();
  const options = items;
  const indexed = useMemo(() => open
    ? options.map((option) => ({
      option,
      name: normalizeSearchText(option.name),
      code: normalizeSearchText(option.code),
      searchText: option.searchText ? normalizeSearchText(option.searchText) : '',
    }))
    : [], [open, options]);
  const visible = useMemo(() => {
    if (!open) return [];
    const term = normalizeSearchText(query.trim());
    if (!term) return options;
    return indexed.filter((entry) => entry.name.includes(term) || entry.code.includes(term) || (entry.searchText !== '' && entry.searchText.includes(term))).map((entry) => entry.option);
  }, [open, query, options, indexed]);
  const current = open ? visible.findIndex((option) => option.code === active) : -1;
  const selectedOption = options.find((option) => option.code === value);
  const selected = valueLabel ?? selectedOption?.name ?? value;

  useEffect(() => {
    if (!open) {
      setQuery('');
      setActive(value);
      setScrollable(false);
      pointer.current = null;
      scrollActiveIntoView.current = true;
    }
  }, [open, value]);
  useEffect(() => {
    if (!open || !scrollActiveIntoView.current) return;
    list.current?.querySelector<HTMLElement>('[data-active=true]')?.scrollIntoView?.({ block: 'center' });
  }, [active, open]);
  useLayoutEffect(() => {
    if (!open) return;
    const element = list.current;
    if (!element) return;
    const update = () => {
      const next = element.scrollHeight > element.clientHeight + 1;
      setScrollable((prev) => (prev === next ? prev : next));
    };
    update();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, [open, visible.length]);

  function choose(code: string) {
    onChange(code);
    onOpenChange(false);
    if (onRestoreFocus) onRestoreFocus();
    else restorePanelFocus(selectFocusTarget?.current ?? trigger.current);
  }

  return <>
    <button ref={trigger} id={triggerId} type="button" disabled={disabled} className={triggerClassName ? (open ? `${triggerClassName} record-active` : triggerClassName) : iconTrigger ? (open ? 'icon-button record-active' : 'icon-button') : settings ? 'language-picker settings-dropdown' : capsule ? 'language-picker dropdown-capsule' : 'language-picker'} aria-label={`${label}: ${selected}`}
      aria-hidden={hiddenTrigger || undefined} inert={hiddenTrigger} tabIndex={hiddenTrigger ? -1 : triggerTabIndex}
      data-tooltip={showTooltip && !settings && !open ? (triggerTitle ?? description) : undefined}
      data-tooltip-side={showTooltip && !settings ? side : undefined}
      aria-description={description} aria-haspopup="dialog" aria-expanded={open}
      onMouseDown={preventTriggerMouseFocus ? (event) => event.preventDefault() : undefined}
      onPointerDown={(event) => { pointer.current = { x: event.clientX, y: event.clientY }; }}
      onClick={() => {
        if (disabled) return;
        const next = !open;
        onOpenChange(next);
        if (!next && onRestoreFocus) onRestoreFocus();
      }}>
      {iconTrigger ?? <>
        {!valueLabel && selectedOption?.leading
          ? <span className="language-option-label">{selectedOption.leading}<span className="language-picker-text">{selected}</span></span>
          : !valueLabel && selectedOption?.icon
            ? <span className="language-option-label"><ServiceMark icon={selectedOption.icon} monochrome={selectedOption.monochrome} className="language-option-icon" /><span className="language-picker-text">{selected}</span></span>
            : <span>{selected}</span>}
        {settings ? <ChevronsUpDown aria-hidden="true" /> : <ChevronDown aria-hidden="true" />}
      </>}
    </button>
    {open && <FloatingPanel anchor={trigger} onRestoreFocus={onRestoreFocus} onClose={() => onOpenChange(false)} label={label} role="dialog" width={menuWidth} side={side} align={align} swallowOutside={swallowOutside} className={settings ? 'language-popover settings-popover' : 'language-popover'} dismissOnSettingsScroll={settings}>
      {searchable && <label className="language-search"><Search aria-hidden="true" /><input role="combobox" aria-label={t('searchLanguage')}
        aria-expanded="true" aria-controls={id} aria-activedescendant={current >= 0 ? `${id}-${current}` : undefined}
        placeholder={t('searchPlaceholder')} value={query} onChange={(event) => {
          const nextQuery = event.target.value;
          setQuery(nextQuery);
          const term = normalizeSearchText(nextQuery.trim());
          const matches = term
            ? indexed.filter((entry) => entry.name.includes(term) || entry.code.includes(term) || (entry.searchText !== '' && entry.searchText.includes(term))).map((entry) => entry.option)
            : options;
          scrollActiveIntoView.current = true;
          setActive(matches.find((option) => option.code === value)?.code ?? matches[0]?.code ?? '');
        }} onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.keyCode === 229 || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
          if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            if (visible.length === 0) return;
            event.preventDefault();
            const index = nextWrappedIndex(current, event.key === 'ArrowDown' ? 1 : -1, visible.length);
            scrollActiveIntoView.current = true;
            setActive(visible[index]?.code ?? '');
          } else if (event.key === 'Enter') {
            event.preventDefault();
            if (visible[current]) choose(visible[current].code);
          }
        }} /></label>}
      <div ref={list} id={id} role="listbox" aria-label={label} className="language-options" data-scrollable={scrollable || undefined} onKeyDown={(event) => {
        if (searchable || event.nativeEvent.isComposing || event.keyCode === 229 || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
        if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
          if (visible.length === 0) return;
          event.preventDefault();
          const index = nextWrappedIndex(current, event.key === 'ArrowDown' ? 1 : -1, visible.length);
          scrollActiveIntoView.current = true;
          setActive(visible[index]?.code ?? '');
          event.currentTarget.querySelectorAll<HTMLButtonElement>('button')[index]?.focus();
        } else if (event.key === 'Enter' && visible[current]) {
          event.preventDefault();
          choose(visible[current].code);
        }
      }}>
        {visible.map((option, index) => <button key={option.code} id={`${id}-${index}`} type="button" role="option"
          aria-selected={value === option.code} data-active={active === option.code} tabIndex={-1}
          onPointerMove={(event) => {
            if (document.documentElement.dataset.windowMoving === 'true') return;
            if (pointer.current && pointer.current.x === event.clientX && pointer.current.y === event.clientY) return;
            pointer.current = { x: event.clientX, y: event.clientY };
            if (active !== option.code) {
              scrollActiveIntoView.current = false;
              setActive(option.code);
            }
            if (!searchable && list.current?.contains(document.activeElement) && document.activeElement !== event.currentTarget) {
              event.currentTarget.focus({ preventScroll: true });
            }
          }}
          onMouseDown={(event) => event.preventDefault()} onClick={() => choose(option.code)}>
          {option.leading
            ? <span className="language-option-label">{option.leading}<span>{option.name}</span>{option.hint && <span className="language-option-hint">{option.hint}</span>}</span>
            : option.icon
              ? <span className="language-option-label"><ServiceMark icon={option.icon} monochrome={option.monochrome} className="language-option-icon" /><span>{option.name}</span>{option.hint && <span className="language-option-hint">{option.hint}</span>}</span>
              : option.hint
                ? <span className="language-option-label"><span>{option.name}</span><span className="language-option-hint">{option.hint}</span></span>
                : <span>{option.name}</span>}
          {value === option.code && <Check aria-hidden="true" />}
        </button>)}
        {!visible.length && <div className="language-no-results">{t('noMatches')}</div>}
      </div>
    </FloatingPanel>}
  </>;
}

export function ServiceMark({ icon, monochrome, className }: { icon: string; monochrome?: boolean; className: string }) {
  if (monochrome) {
    return <span className={`${className} history-symbol`} aria-hidden="true" style={{ '--symbol-url': `url("${icon}")` } as CSSProperties} />;
  }
  return <img className={className} src={icon} alt="" aria-hidden="true" />;
}
