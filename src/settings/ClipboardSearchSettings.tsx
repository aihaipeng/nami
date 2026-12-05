import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ClipboardSearchMode, ClipboardSearchOptions } from '../shared/clipboardSearch';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import type { Translate } from '../shared/i18n';
import { SettingsField } from './SettingsField';

const modes = { exact: 'clipboardSearchExact', fuzzy: 'clipboardSearchFuzzy', regex: 'clipboardSearchRegex', mixed: 'clipboardSearchMixed' } as const;

export function ClipboardSearchRuleRow({ t, search, available, storageUnavailable = false, locale }: {
  t: Translate;
  search: ClipboardSearchOptions;
  available: boolean;
  storageUnavailable?: boolean;
  locale: string;
}) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const pending = useRef(false);

  useEffect(() => { setOpen(false); }, [locale]);

  async function save(mode: ClipboardSearchMode) {
    if (!available || pending.current) return;
    pending.current = true;
    setBusy(true);
    setError(false);
    try { await invoke('clipboard_search_set', { search: { mode, body: true, note: true, imageText: true } }); }
    catch { setError(true); }
    finally { pending.current = false; setBusy(false); }
  }

  return <>
    <SettingsField label={t('clipboardSearchRule')} hint={t('clipboardSearchRuleHelp')} t={t} className="clipboard-option-row">
      {available ? <div className="clipboard-picker" data-pending={busy || undefined}>
        <SearchableDropdown
          value={search.mode}
          label={t('clipboardSearchRule')}
          items={Object.entries(modes).map(([code, label]) => ({ code, name: t(label) }))}
          t={t}
          settings
          searchable={false}
          open={open}
          onOpenChange={(next) => { if (!next || !pending.current) setOpen(next); }}
          description={t('clipboardSearchRuleHelp')}
          onChange={(mode) => { if (mode !== search.mode) void save(mode as ClipboardSearchMode); }}
        />
      </div> : <span className="settings-badge">{t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable')}</span>}
    </SettingsField>
    {error && <p className="clipboard-setting-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
  </>;
}
