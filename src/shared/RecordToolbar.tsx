import type { RefObject } from 'react';
import type { ViewProps } from '../App';
import { HistoryIcon } from '../translation/HistoryIcon';
import { HistoryWordmark } from './HistoryWordmark';

function CommandHint({ letter }: { letter: string }) {
  return <span className="history-command-hint" aria-hidden="true">{letter}</span>;
}

export function RecordToolbar({ t, snapshot, command, query, onQuery, search, onDetailsToggle, searchHint, pinHint }: Pick<ViewProps, 't' | 'snapshot' | 'command'> & {
  query: string; onQuery: (value: string) => void;
  search: RefObject<HTMLInputElement | null>; onDetailsToggle?: () => void; searchHint?: string; pinHint?: string;
}) {
  const state = snapshot.window;
  const searchLabel = t('searchClipboard');
  return <header className="history-toolbar" onMouseDown={(event) => {
    if ((event.target as HTMLElement).closest('button')) event.preventDefault();
  }}>
    <HistoryWordmark />
    <label className="history-search">{searchHint ? <CommandHint letter={searchHint} /> : <HistoryIcon name="magnifyingglass" />}<input ref={search} type="search" aria-label={searchLabel} placeholder={searchLabel} aria-keyshortcuts={searchHint ? `Meta+${searchHint}` : undefined} value={query} onChange={(event) => onQuery(event.target.value)} />
      <button type="button" hidden={!query} aria-label={t('clearClipboardSearch')} data-tooltip={t('clearSearch')} data-tooltip-side="bottom" onClick={() => { onQuery(''); search.current?.focus(); }}><HistoryIcon name="xmark.circle.fill" /></button>
    </label>
    <button type="button" className="icon-button history-pin" data-tooltip={t(state.clipboardPinned ? 'unpin' : 'pin')} data-tooltip-side="bottom" aria-label={t(state.clipboardPinned ? 'unpinRecordsAria' : 'pinRecordsAria')} aria-pressed={state.clipboardPinned} aria-keyshortcuts={pinHint ? `Meta+${pinHint}` : undefined} onClick={() => void command('window_pin', { region: 'clipboard', pinned: !state.clipboardPinned })}>{pinHint ? <CommandHint letter={pinHint} /> : <HistoryIcon name={state.clipboardPinned ? 'pin.fill' : 'pin'} />}</button>
    <button type="button" className="icon-button records-details" data-tooltip={t(state.clipboardDetailVisible ? 'collapseDetails' : 'expandDetails')} data-tooltip-side="bottom" aria-label={t(state.clipboardDetailVisible ? 'collapseDetails' : 'expandDetails')} aria-expanded={state.clipboardDetailVisible} onClick={onDetailsToggle ?? (() => { void command('records_details_toggle'); })}><HistoryIcon name={state.clipboardDetailVisible ? 'chevron.left' : 'chevron.right'} /></button>
  </header>;
}
