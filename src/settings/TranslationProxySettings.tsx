import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import type { TranslationPreferences } from '../shared/contracts';
import { SETTINGS_AUTO_SAVE_DELAY_MS, registerSettingsFlush } from './autoSave';

export function TranslationProxySettings({ t, preferences, native, command, storageUnavailable = false }: Pick<ViewProps, 't' | 'native' | 'command'> & { preferences: TranslationPreferences; storageUnavailable?: boolean }) {
  const [draft, setDraft] = useState<string | null>(null);
  const [error, setError] = useState<'proxyCredentials' | 'proxyUrlInvalid' | 'proxySaveFailed' | null>(null);
  const [saving, setSaving] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const checkbox = useRef<HTMLInputElement>(null);
  const clickingCheckbox = useRef(false);
  const pending = useRef(false);
  const inFlight = useRef<Promise<void> | null>(null);
  const queued = useRef<{ enabled?: boolean; url: string } | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const draftSeq = useRef(0);
  const savedUrlRef = useRef(preferences.proxyUrl);
  savedUrlRef.current = preferences.proxyUrl;
  const value = draft ?? preferences.proxyUrl;
  const url = value.trim();
  const changed = url !== preferences.proxyUrl;
  const credentials = proxyContainsCredentials(url);
  const feedback = credentials ? 'proxyCredentials' : error;

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  useEffect(() => () => clearAutoSave(), []);

  async function save(enabled?: boolean, urlOverride?: string) {
    clearAutoSave();
    const targetUrl = (urlOverride ?? url).trim();
    const targetCredentials = proxyContainsCredentials(targetUrl);
    const targetChanged = targetUrl !== savedUrlRef.current;
    if (storageUnavailable || (enabled === undefined && !targetChanged) || (targetCredentials && enabled !== false)) return;
    if (pending.current) {
      queued.current = { enabled, url: targetUrl };
      if (inFlight.current) await inFlight.current;
      return;
    }
    let run!: Promise<void>;
    run = (async () => {
      pending.current = true;
      setSaving(true);
      let nextOp: { enabled?: boolean; url: string } | null = { enabled, url: targetUrl };
      try {
        while (nextOp) {
          const current = nextOp;
          nextOp = null;
          const savedSeq = draftSeq.current;
          const disablingWithValidChange = current.enabled === false
            && current.url !== savedUrlRef.current
            && proxyUrlLooksValid(current.url);
          const patch = current.enabled === false
            ? (disablingWithValidChange ? { proxyEnabled: false, proxyUrl: current.url } : { proxyEnabled: false })
            : current.enabled === true ? { proxyEnabled: true, proxyUrl: current.url } : { proxyUrl: current.url };
          setError(null);
          try {
            if (native) await invoke('translation_preferences_set', patch);
            else await command('translation_preferences_set', patch);
            if ('proxyUrl' in patch && patch.proxyUrl !== undefined) {
              savedUrlRef.current = patch.proxyUrl;
            }
            if (!queued.current && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
              setDraft(null);
            }
          } catch (error) {
            if (disablingWithValidChange && (error === 'proxy_credentials' || error === 'proxy_url')) {
              try {
                if (native) await invoke('translation_preferences_set', { proxyEnabled: false });
                else await command('translation_preferences_set', { proxyEnabled: false });
                if (!queued.current && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
                  setDraft(null);
                }
              } catch (fallbackError) {
                setError(fallbackError === 'proxy_credentials' ? 'proxyCredentials' : fallbackError === 'proxy_url' ? 'proxyUrlInvalid' : 'proxySaveFailed');
              }
            } else {
              setError(error === 'proxy_credentials' ? 'proxyCredentials' : error === 'proxy_url' ? 'proxyUrlInvalid' : 'proxySaveFailed');
            }
          }
          if (queued.current) {
            nextOp = queued.current;
            queued.current = null;
          }
        }
      } finally {
        pending.current = false;
        setSaving(false);
        if (inFlight.current === run) inFlight.current = null;
      }
    })();
    inFlight.current = run;
    await run;
  }

  const latestSaveRef = useRef(save);
  latestSaveRef.current = save;
  const flushRef = useRef<() => 'ok' | Promise<'ok'>>(() => {
    if (draft !== null && changed && !credentials) {
      return save().then(() => 'ok');
    }
    if (inFlight.current) {
      return inFlight.current.then(() => 'ok');
    }
    return 'ok';
  });
  flushRef.current = () => {
    if (draft !== null && changed && !credentials) {
      return save().then(() => 'ok');
    }
    if (inFlight.current) {
      return inFlight.current.then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function handleChange(nextRaw: string) {
    draftSeq.current += 1;
    setDraft(nextRaw);
    setError(null);
    clearAutoSave();
    const nextUrl = nextRaw.trim();
    if (nextUrl === preferences.proxyUrl || proxyContainsCredentials(nextUrl)) return;
    autoSaveTimer.current = window.setTimeout(() => {
      autoSaveTimer.current = null;
      void latestSaveRef.current();
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  return <section aria-labelledby="translation-connection-heading">
    <div className="settings-section-heading">
      <h2 id="translation-connection-heading">{t('settingsConnection')}</h2>
    </div>
    {storageUnavailable ? <div className="settings-group">
      <div className="settings-field">
        <span className="settings-field-content">{t('useHttpProxy')}</span>
        <span className="settings-badge">{t('storageUnavailable')}</span>
      </div>
    </div> : <form className="settings-group" onSubmit={(event) => {
      event.preventDefault();
      input.current?.focus({ preventScroll: true });
      void save();
    }}>
      <div className="settings-field" style={{ flexDirection: 'column', alignItems: 'stretch', gap: '8px', paddingBlock: '8px' }}>
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '12px' }}>
          <span id="translation-proxy-label" className="settings-field-content" style={preferences.proxyEnabled ? undefined : { color: 'var(--settings-secondary)' }}>{t('useHttpProxy')}</span>
          <input ref={checkbox} id="translation-proxy-enabled" className="settings-checkbox" type="checkbox" aria-labelledby="translation-proxy-label" aria-disabled={saving || undefined}
            aria-describedby={feedback ? 'translation-proxy-error' : undefined} checked={preferences.proxyEnabled}
            onMouseDown={() => {
              clickingCheckbox.current = true;
              requestAnimationFrame(() => { clickingCheckbox.current = false; });
            }}
            onChange={(event) => { clickingCheckbox.current = false; void save(event.target.checked); }} />
        </div>
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '12px', flexWrap: 'wrap' }}>
          <label htmlFor="translation-proxy-url" className="settings-field-content" style={{ color: 'var(--settings-secondary)', fontSize: '12px' }}>{t('httpProxy')}</label>
          <input ref={input} id="translation-proxy-url" className="settings-text-input" style={{ flex: '1 1 200px', maxWidth: '240px', width: '100%', textAlign: 'start' }} value={value} placeholder="http://proxy.example.com:8080"
            readOnly={saving} spellCheck={false} autoComplete="off" aria-invalid={feedback === 'proxyCredentials' || feedback === 'proxyUrlInvalid'}
            aria-describedby={feedback ? 'translation-proxy-error' : undefined}
            onChange={(event) => handleChange(event.target.value)}
            onBlur={(event) => {
              if (clickingCheckbox.current || event.relatedTarget === checkbox.current) return;
              if (draft !== null && changed && !credentials && !pending.current) void save();
            }}
            onKeyDown={(event) => { if (event.key === 'Escape' && !saving) { clearAutoSave(); setDraft(null); setError(null); } }} />
        </div>
      </div>
      {feedback && <p id="translation-proxy-error" className="settings-field-note settings-error" role="alert">{t(feedback)}</p>}
    </form>}
  </section>;
}

function proxyContainsCredentials(value: string) {
  if (value.split('://', 2)[1]?.split(/[/?#]/)[0]?.includes('@')) return true;
  try {
    const url = new URL(value);
    return Boolean(url.username || url.password);
  } catch {
    return false;
  }
}

function proxyUrlLooksValid(value: string) {
  if (!value) return true;
  if (proxyContainsCredentials(value)) return false;
  try {
    const parsed = new URL(value);
    return (parsed.protocol === 'http:' || parsed.protocol === 'https:') && Boolean(parsed.hostname);
  } catch {
    return false;
  }
}
