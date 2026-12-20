import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Check } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  defaultProxyScopes,
  type ProxyScopeKey,
  type ProxyScopes,
  type TranslationPreferences,
} from '../shared/contracts';
import { ServiceMark } from '../shared/SearchableDropdown';
import { translationServices } from '../shared/translationServices';
import { useActionDone } from '../shared/useActionDone';
import { SETTINGS_AUTO_SAVE_DELAY_MS, registerSettingsFlush } from './autoSave';
import { SettingsField, SettingsHelpTip } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

const SCOPE_ROWS: readonly {
  key: ProxyScopeKey;
  settingKey: string;
  inputId: string;
  labelKey: 'proxyScopeMicrosoft' | 'proxyScopeGoogle' | 'clipboardLinkPreviews';
}[] = [
  {
    key: 'microsoft',
    settingKey: 'system.proxyScopeMicrosoft',
    inputId: 'network-proxy-scope-microsoft',
    labelKey: 'proxyScopeMicrosoft',
  },
  {
    key: 'google',
    settingKey: 'system.proxyScopeGoogle',
    inputId: 'network-proxy-scope-google',
    labelKey: 'proxyScopeGoogle',
  },
  {
    key: 'linkPreview',
    settingKey: 'system.proxyScopeLinkPreview',
    inputId: 'network-proxy-scope-link-preview',
    labelKey: 'clipboardLinkPreviews',
  },
];

function ProxyScopeIcon({ scope }: { scope: ProxyScopeKey }) {
  if (scope === 'microsoft') {
    return <ServiceMark icon={translationServices.edge.icon} className="settings-field-icon-media" />;
  }
  if (scope === 'google') {
    return <ServiceMark icon={translationServices.google.icon} className="settings-field-icon-media" />;
  }
  return <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
    <circle cx="12" cy="12" r="10" fill="#2997FF" fillOpacity="0.2" stroke="#2997FF" strokeWidth="1.8" />
    <ellipse cx="12" cy="12" rx="4.4" ry="10" stroke="#2997FF" strokeWidth="1.65" />
    <path d="M2.2 12h19.6" stroke="#2997FF" strokeWidth="1.65" />
  </svg>;
}

export function ProxySettingsSection({ t, preferences, native, command, storageUnavailable = false }: Pick<ViewProps, 't' | 'native' | 'command'> & {
  preferences: TranslationPreferences;
  storageUnavailable?: boolean;
}) {
  const toast = useSettingsToast();
  const [draft, setDraft] = useState<string | null>(null);
  const [credentialsError, setCredentialsError] = useState(false);
  const [scopeDraft, setScopeDraft] = useState<ProxyScopes | null>(null);
  const [saving, setSaving] = useState(false);
  const [importing, setImporting] = useState(false);
  const importAction = useActionDone(t.locale);
  const importDone = importAction.doneKey === 'import';

  const inputRef = useRef<HTMLInputElement>(null);
  const importBtn = useRef<HTMLButtonElement>(null);
  const scopeInputs = useRef<Partial<Record<ProxyScopeKey, HTMLInputElement | null>>>({});
  const clickingScope = useRef(false);
  const clickingImport = useRef(false);
  const pending = useRef(false);
  const inFlight = useRef<Promise<boolean> | null>(null);
  const queued = useRef<{ url?: string; scopes?: ProxyScopes } | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const draftSeq = useRef(0);
  const unmounted = useRef(false);
  const savedUrlRef = useRef(preferences.proxyUrl);
  savedUrlRef.current = preferences.proxyUrl;

  const storedScopes = preferences.proxyScopes ?? defaultProxyScopes;
  const activeScopes = scopeDraft ?? storedScopes;
  const latestScopesRef = useRef(activeScopes);
  latestScopesRef.current = activeScopes;

  const displayedValue = draft ?? preferences.proxyUrl;
  const trimmedValue = displayedValue.trim();
  const hasCredentials = trimmedValue.includes('@');
  const credentialsInvalid = hasCredentials || credentialsError;
  const canEnableScopes = !storageUnavailable && trimmedValue.length > 0 && !hasCredentials;

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  function flashImportDone() {
    importAction.run('import', () => true);
  }

  useEffect(() => {
    unmounted.current = false;
    return () => {
      unmounted.current = true;
      clearAutoSave();
    };
  }, []);

  async function persistPatch(patch: Record<string, unknown>) {
    if (native) await invoke('translation_preferences_set', patch);
    else await command('translation_preferences_set', patch);
  }

  async function runQueued(initial: { url?: string; scopes?: ProxyScopes }): Promise<boolean> {
    if (pending.current) {
      queued.current = {
        url: initial.url !== undefined ? initial.url : queued.current?.url,
        scopes: initial.scopes !== undefined ? initial.scopes : queued.current?.scopes,
      };
      if (inFlight.current) return await inFlight.current;
      return true;
    }
    let run!: Promise<boolean>;
    run = (async () => {
      pending.current = true;
      setSaving(true);
      let nextOp: { url?: string; scopes?: ProxyScopes } | null = initial;
      let lastSucceeded = true;
      try {
        while (nextOp) {
          const current = nextOp;
          nextOp = null;
          const savedSeq = draftSeq.current;
          const patch: Record<string, unknown> = {};
          if (current.url !== undefined) patch.proxyUrl = current.url;
          if (current.scopes !== undefined) patch.proxyScopes = current.scopes;
          if (Object.keys(patch).length > 0) {
            if (current.url !== undefined) setCredentialsError(false);
            try {
              await persistPatch(patch);
              lastSucceeded = true;
              if (current.url !== undefined) {
                savedUrlRef.current = current.url;
                if (!queued.current && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
                  setDraft(null);
                }
              }
              if (current.scopes !== undefined && !queued.current?.scopes) {
                setScopeDraft(null);
              }
            } catch (saveError) {
              lastSucceeded = false;
              if (current.url !== undefined && saveError === 'proxy_credentials') {
                setCredentialsError(true);
                toast.error(t('proxyManualCredentialsUnsupported'));
              } else if (!unmounted.current) {
                toast.error(t('proxySaveFailed'));
              }
              if (current.scopes !== undefined) {
                setScopeDraft(null);
                queued.current = queued.current ? { ...queued.current, scopes: undefined } : null;
              }
            }
          }
          if (queued.current && (queued.current.url !== undefined || queued.current.scopes !== undefined)) {
            nextOp = queued.current;
            queued.current = null;
          }
        }
        return lastSucceeded;
      } finally {
        pending.current = false;
        setSaving(false);
        if (inFlight.current === run) inFlight.current = null;
      }
    })();
    inFlight.current = run;
    return await run;
  }

  async function saveRaw(rawOverride?: string): Promise<boolean> {
    clearAutoSave();
    if (storageUnavailable) return true;
    const targetUrl = (rawOverride ?? displayedValue).trim();
    if (targetUrl.includes('@')) {
      setCredentialsError(true);
      toast.error(t('proxyManualCredentialsUnsupported'));
      return false;
    }
    if (targetUrl === savedUrlRef.current) return true;
    return await runQueued({ url: targetUrl });
  }

  const latestSaveRef = useRef(saveRaw);
  latestSaveRef.current = saveRaw;
  const flushRef = useRef<() => 'ok' | 'blocked' | Promise<'ok' | 'blocked'>>(() => 'ok');
  flushRef.current = () => {
    const trimmed = displayedValue.trim();
    if (trimmed.includes('@')) {
      setCredentialsError(true);
      toast.error(t('proxyManualCredentialsUnsupported'));
      return 'blocked';
    }
    if (draft !== null && trimmed !== savedUrlRef.current) {
      return saveRaw(displayedValue).then((ok) => (ok ? 'ok' : 'blocked'));
    }
    if (inFlight.current) {
      return inFlight.current.then((ok) => (ok ? 'ok' : 'blocked'));
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function updateDraft(nextRaw: string) {
    draftSeq.current += 1;
    setDraft(nextRaw);
    setCredentialsError(false);
    importAction.clear('import');
    clearAutoSave();

    const trimmed = nextRaw.trim();
    if (trimmed.includes('@') || trimmed === savedUrlRef.current) return;
    autoSaveTimer.current = window.setTimeout(() => {
      autoSaveTimer.current = null;
      void latestSaveRef.current(nextRaw);
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  async function handleImportSystem() {
    clickingImport.current = false;
    if (storageUnavailable || importing) return;
    importAction.clear('import');
    setCredentialsError(false);
    setImporting(true);
    let detected: string | null = null;
    try {
      detected = native ? await invoke<string | null>('proxy_detect_system') : null;
    } catch (error) {
      if (unmounted.current) return;
      const code = typeof error === 'string' ? error : error instanceof Error ? error.message : '';
      if (code === 'proxy_credentials_unsupported') {
        setImporting(false);
        toast.error(t('proxySystemCredentialsUnsupported'));
        return;
      }
      detected = null;
    }
    if (unmounted.current) return;
    setImporting(false);
    const trimmed = detected?.trim() ?? '';
    if (!trimmed) {
      toast.error(t('proxySystemNotFound'));
      return;
    }
    if (trimmed.includes('@')) {
      toast.error(t('proxySystemCredentialsUnsupported'));
      return;
    }
    clearAutoSave();
    draftSeq.current += 1;
    if (trimmed !== savedUrlRef.current) {
      setDraft(trimmed);
      const saved = await runQueued({ url: trimmed });
      if (!unmounted.current && saved) flashImportDone();
      return;
    }
    setDraft(null);
    flashImportDone();
  }

  async function toggleScope(key: ProxyScopeKey, checked: boolean) {
    clickingScope.current = false;
    if (storageUnavailable) return;
    if (checked && !canEnableScopes) return;
    clearAutoSave();

    const nextScopes: ProxyScopes = { ...latestScopesRef.current, [key]: checked };
    latestScopesRef.current = nextScopes;
    setScopeDraft(nextScopes);
    const urlChanged = !hasCredentials && trimmedValue !== savedUrlRef.current;
    await runQueued({
      ...(urlChanged ? { url: trimmedValue } : {}),
      scopes: nextScopes,
    });
  }

  function handleFieldBlur(relatedTarget: EventTarget | null) {
    const isScopeInput = relatedTarget !== null && SCOPE_ROWS.some((row) => scopeInputs.current[row.key] === relatedTarget);
    if (
      clickingScope.current
      || clickingImport.current
      || isScopeInput
      || relatedTarget === importBtn.current
    ) {
      return;
    }
    if (hasCredentials) {
      setCredentialsError(true);
      return;
    }
    if (draft !== null && trimmedValue !== savedUrlRef.current && !pending.current) {
      void saveRaw(displayedValue);
    }
  }

  function handleInputKeyDown(event: React.KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Enter' && !saving) {
      event.preventDefault();
      void saveRaw(displayedValue);
    } else if (event.key === 'Escape' && !saving) {
      if (draft !== null || credentialsError) {
        event.preventDefault();
        event.stopPropagation();
      }
      clearAutoSave();
      importAction.clear('import');
      setDraft(null);
      setScopeDraft(null);
      setCredentialsError(false);
    }
  }

  return <section aria-labelledby="network-proxy-heading">
    <div className="settings-section-heading">
      <h2 id="network-proxy-heading">{t('networkProxyHeading')}</h2>
      {storageUnavailable && <span className="settings-badge">{t('storageUnavailable')}</span>}
    </div>
    <form className="settings-group" onSubmit={(event) => {
      event.preventDefault();
      void saveRaw();
    }}>
      <div className="settings-search-row" data-setting-key="system.proxyServer">
        <div className="settings-field settings-proxy-server-row" data-dimmed={storageUnavailable || undefined}>
          <div className="settings-field-main">
            <div className="settings-field-label-row">
              <label className="settings-field-content" htmlFor="network-proxy-address">{t('proxyServer')}</label>
              <SettingsHelpTip text={t('proxyAddressHelp')} />
            </div>
          </div>
          <input
            ref={inputRef}
            id="network-proxy-address"
            type="text"
            className="settings-text-input settings-proxy-address-input"
            value={displayedValue}
            placeholder="http://127.0.0.1:7890"
            disabled={storageUnavailable}
            spellCheck={false}
            autoComplete="off"
            aria-label={t('proxyServer')}
            aria-invalid={credentialsInvalid || undefined}
            onChange={(event) => updateDraft(event.target.value)}
            onBlur={(event) => handleFieldBlur(event.relatedTarget)}
            onKeyDown={handleInputKeyDown}
          />
          <div className="settings-proxy-import-slot">
            <button
              ref={importBtn}
              id="network-proxy-import-system"
              type="button"
              className="settings-action settings-proxy-import"
              disabled={storageUnavailable || importing}
              onMouseDown={() => {
                clickingImport.current = true;
                requestAnimationFrame(() => { clickingImport.current = false; });
              }}
              onClick={() => void handleImportSystem()}
            >
              {importDone && <Check className="settings-action-done-icon" aria-hidden="true" />}
              <span>{t(importDone ? 'proxyImportedFromSystem' : 'proxyImportFromSystem')}</span>
            </button>
          </div>
        </div>
      </div>

      {SCOPE_ROWS.map((row) => {
        const rowDisabled = storageUnavailable || (!canEnableScopes && !activeScopes[row.key]);
        const checked = activeScopes[row.key];
        return <div
          key={row.key}
          className="settings-search-row"
          data-setting-key={row.settingKey}
          onMouseDown={() => {
            if (rowDisabled) return;
            clickingScope.current = true;
            requestAnimationFrame(() => { clickingScope.current = false; });
          }}
        >
          <SettingsField
            htmlFor={row.inputId}
            icon={<ProxyScopeIcon scope={row.key} />}
            label={t(row.labelKey)}
            dimmed={!canEnableScopes}
          >
            <input
              ref={(element) => {
                scopeInputs.current[row.key] = element;
              }}
              id={row.inputId}
              className="settings-sv-check"
              type="checkbox"
              disabled={rowDisabled}
              checked={checked}
              onChange={(event) => void toggleScope(row.key, event.target.checked)}
            />
          </SettingsField>
        </div>;
      })}
    </form>
  </section>;
}
