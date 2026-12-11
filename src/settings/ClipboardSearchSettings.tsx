import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ClipboardSearchMode, ClipboardSearchOptions } from '../shared/clipboardSearch';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import type { MessageKey, Translate } from '../shared/i18n';
import { SettingsField } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

const modes = {
  exact: 'clipboardSearchExact',
  fuzzy: 'clipboardSearchFuzzy',
  regex: 'clipboardSearchRegex',
  mixed: 'clipboardSearchMixed',
} as const;

const modeSubtitles: Record<ClipboardSearchMode, MessageKey> = {
  exact: 'clipboardSearchExactSubtitle',
  fuzzy: 'clipboardSearchFuzzySubtitle',
  regex: 'clipboardSearchRegexSubtitle',
  mixed: 'clipboardSearchMixedSubtitle',
};

export function ClipboardSearchRuleRow({ t, search, available, storageUnavailable = false, locale }: {
  t: Translate;
  search: ClipboardSearchOptions;
  available: boolean;
  storageUnavailable?: boolean;
  locale: string;
}) {
  const id = useId();
  const toast = useSettingsToast();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);

  useEffect(() => { setOpen(false); }, [locale]);

  async function save(mode: ClipboardSearchMode) {
    if (!available || pending.current) return;
    pending.current = true;
    setBusy(true);
    try { await invoke('clipboard_search_set', { search: { mode, body: true, note: true, imageText: true } }); }
    catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { pending.current = false; setBusy(false); }
  }

  return <SettingsField
    htmlFor={available ? `${id}-search-rule` : undefined}
    label={t('clipboardSearchRule')}
    subtitle={t(modeSubtitles[search.mode])}
    className="clipboard-option-row"
  >
    {available ? <div className="clipboard-picker" data-pending={busy || undefined}>
      <SearchableDropdown
        id={`${id}-search-rule`}
        value={search.mode}
        label={t('clipboardSearchRule')}
        items={Object.entries(modes).map(([code, label]) => ({ code, name: t(label) }))}
        t={t}
        settings
        side="bottom"
        searchable={false}
        open={open}
        onOpenChange={(next) => { if (!next || !pending.current) setOpen(next); }}
        onChange={(mode) => { if (mode !== search.mode) void save(mode as ClipboardSearchMode); }}
      />
    </div> : <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>}
  </SettingsField>;
}
