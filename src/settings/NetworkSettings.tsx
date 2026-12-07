import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import type { ViewProps } from '../App';
import { defaultProxyScopes, type ProxyScopes, type TranslationPreferences } from '../shared/contracts';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { SETTINGS_AUTO_SAVE_DELAY_MS, registerSettingsFlush } from './autoSave';
import { SettingsField } from './SettingsField';

type ProxyProtocol = 'http' | 'https' | 'socks5';
type ProxyDraft = { protocol: ProxyProtocol; host: string; port: string };
type ProxyErrorCode = 'proxyCredentials' | 'proxyUrlInvalid' | 'proxySaveFailed';
type ValidationIssue = { code: 'proxyCredentials' | 'proxyUrlInvalid'; host: boolean; port: boolean };

const PROTOCOLS: readonly { code: ProxyProtocol; name: string }[] = [
  { code: 'http', name: 'HTTP' },
  { code: 'https', name: 'HTTPS' },
  { code: 'socks5', name: 'SOCKS5' },
];

function parseProxyParts(raw: string): ProxyDraft {
  const trimmed = raw.trim();
  if (!trimmed) return { protocol: 'http', host: '', port: '' };
  let protocol: ProxyProtocol = 'http';
  let rest = trimmed;
  const schemeMatch = /^(https?|socks5h?):\/\//i.exec(trimmed);
  if (schemeMatch) {
    const scheme = schemeMatch[1].toLowerCase();
    protocol = scheme === 'https' ? 'https' : scheme.startsWith('socks5') ? 'socks5' : 'http';
    rest = trimmed.slice(schemeMatch[0].length);
  }
  const slashIndex = rest.search(/[/?#]/);
  const authority = slashIndex === -1 ? rest : rest.slice(0, slashIndex);
  const suffix = slashIndex === -1 ? '' : rest.slice(slashIndex);
  if (authority.startsWith('[')) {
    const close = authority.indexOf(']');
    if (close !== -1) {
      const afterBracket = authority.slice(close + 1);
      if (afterBracket.startsWith(':') && /^\d+$/.test(afterBracket.slice(1))) {
        return {
          protocol,
          host: `${authority.slice(0, close + 1)}${suffix}`,
          port: afterBracket.slice(1),
        };
      }
    }
    return { protocol, host: `${authority}${suffix}`, port: '' };
  }
  const colonCount = (authority.match(/:/g) ?? []).length;
  const lastColon = authority.lastIndexOf(':');
  if (lastColon !== -1 && (colonCount === 1 || authority.includes('@'))) {
    const maybePort = authority.slice(lastColon + 1);
    if (/^\d+$/.test(maybePort)) {
      return {
        protocol,
        host: `${authority.slice(0, lastColon)}${suffix}`,
        port: maybePort,
      };
    }
  }
  return { protocol, host: rest, port: '' };
}

function buildProxyUrl(parts: ProxyDraft): string {
  const host = parts.host.trim();
  const port = parts.port.trim();
  if (!host && !port) return '';
  if (!host) return `${parts.protocol}://:${port}`;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(host)) {
    return port ? `${host}:${port}` : host;
  }
  const formattedHost = host.includes(':') && !host.startsWith('[') && !host.includes('@') && !host.includes('/')
    ? `[${host}]`
    : host;
  return port ? `${parts.protocol}://${formattedHost}:${port}` : `${parts.protocol}://${formattedHost}`;
}

function proxyContainsCredentials(value: string) {
  if (value.split('://', 2)[1]?.split(/[/?#]/)[0]?.includes('@')) return true;
  if (value.includes('@')) return true;
  try {
    const url = new URL(value);
    return Boolean(url.username || url.password);
  } catch {
    return false;
  }
}

function portLooksValid(port: string): boolean {
  if (!port) return true;
  if (!/^\d{1,5}$/.test(port)) return false;
  const num = Number(port);
  return num >= 1 && num <= 65535;
}

function proxyUrlLooksValid(value: string) {
  if (!value) return true;
  if (proxyContainsCredentials(value)) return false;
  try {
    const parsed = new URL(value);
    const schemeOk = parsed.protocol === 'http:' || parsed.protocol === 'https:' || parsed.protocol === 'socks5:' || parsed.protocol === 'socks5h:';
    const pathOk = parsed.pathname === '' || parsed.pathname === '/';
    return schemeOk && Boolean(parsed.hostname) && pathOk && !parsed.search && !parsed.hash;
  } catch {
    return false;
  }
}

function inspectProxyDraft(parts: ProxyDraft): ValidationIssue | null {
  const host = parts.host.trim();
  const port = parts.port.trim();
  const url = buildProxyUrl(parts);
  if (!url) return null;
  if (proxyContainsCredentials(url)) {
    return { code: 'proxyCredentials', host: true, port: false };
  }
  const portBad = !portLooksValid(port);
  if (!host) {
    return { code: 'proxyUrlInvalid', host: true, port: portBad };
  }
  if (portBad) {
    return { code: 'proxyUrlInvalid', host: false, port: true };
  }
  return proxyUrlLooksValid(url) ? null : { code: 'proxyUrlInvalid', host: true, port: false };
}

export function NetworkSettings({ t, preferences, native, command, storageUnavailable = false }: Pick<ViewProps, 't' | 'native' | 'command'> & {
  preferences: TranslationPreferences;
  storageUnavailable?: boolean;
}) {
  const id = useId();
  const [draft, setDraft] = useState<ProxyDraft | null>(null);
  const [pendingEnable, setPendingEnable] = useState(false);
  const [validationActive, setValidationActive] = useState(false);
  const [error, setError] = useState<ProxyErrorCode | null>(null);
  const [scopeError, setScopeError] = useState(false);
  const [scopeDraft, setScopeDraft] = useState<ProxyScopes | null>(null);
  const [saving, setSaving] = useState(false);
  const [protocolOpen, setProtocolOpen] = useState(false);

  const serverBar = useRef<HTMLDivElement>(null);
  const hostInput = useRef<HTMLInputElement>(null);
  const portInput = useRef<HTMLInputElement>(null);
  const checkbox = useRef<HTMLInputElement>(null);
  const pendingFocus = useRef<'host' | 'port' | null>(null);
  const clickingCheckbox = useRef(false);
  const pending = useRef(false);
  const inFlight = useRef<Promise<void> | null>(null);
  const queued = useRef<{ enabled?: boolean; url: string } | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const draftSeq = useRef(0);
  const savedUrlRef = useRef(preferences.proxyUrl);
  savedUrlRef.current = preferences.proxyUrl;
  const proxyEnabledRef = useRef(preferences.proxyEnabled);
  proxyEnabledRef.current = preferences.proxyEnabled;
  const pendingEnableRef = useRef(pendingEnable);
  pendingEnableRef.current = pendingEnable;
  const protocolOpenRef = useRef(protocolOpen);
  protocolOpenRef.current = protocolOpen;

  const storedScopes = preferences.proxyScopes ?? defaultProxyScopes;
  const activeScopes = scopeDraft ?? storedScopes;
  const latestScopesRef = useRef(activeScopes);
  latestScopesRef.current = activeScopes;
  const scopeInFlight = useRef(false);
  const queuedScopes = useRef<ProxyScopes | null>(null);

  const savedParts = parseProxyParts(preferences.proxyUrl);
  const parts = draft ?? savedParts;
  const assembledUrl = buildProxyUrl(parts);
  const changed = assembledUrl !== preferences.proxyUrl;
  const isCustomOpen = preferences.proxyEnabled || pendingEnable;
  const draftIssue = inspectProxyDraft(parts);
  const emptyWhileEnabled = preferences.proxyEnabled && !assembledUrl;

  const immediateCredentialIssue = draftIssue?.code === 'proxyCredentials' ? draftIssue : null;
  const shownIssue: ValidationIssue | null = immediateCredentialIssue
    ?? (validationActive ? (draftIssue ?? (emptyWhileEnabled ? { code: 'proxyUrlInvalid', host: true, port: false } : null)) : null);
  const feedback: ProxyErrorCode | null = shownIssue?.code ?? error;
  const hostInvalid = Boolean(shownIssue?.host || error === 'proxyCredentials' || (error === 'proxyUrlInvalid' && !shownIssue));
  const portInvalid = Boolean(shownIssue?.port || (error === 'proxyUrlInvalid' && !shownIssue));
  const showPendingHint = !feedback && pendingEnable && !preferences.proxyEnabled && !assembledUrl;
  const allScopesDisabled = !activeScopes.translation && !activeScopes.linkPreview;

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  useEffect(() => () => clearAutoSave(), []);
  useEffect(() => {
    setProtocolOpen(false);
  }, [t.locale]);
  useEffect(() => {
    if (preferences.proxyEnabled && pendingEnable) {
      setPendingEnable(false);
    }
  }, [preferences.proxyEnabled, pendingEnable]);
  useEffect(() => {
    if (!isCustomOpen || !pendingFocus.current) return;
    const target = pendingFocus.current;
    pendingFocus.current = null;
    (target === 'port' ? portInput.current : hostInput.current)?.focus({ preventScroll: true });
  }, [isCustomOpen]);

  async function persistPatch(patch: Record<string, unknown>) {
    if (native) await invoke('translation_preferences_set', patch);
    else await command('translation_preferences_set', patch);
  }

  async function save(enabledOverride?: boolean, partsOverride?: ProxyDraft) {
    clearAutoSave();
    const targetParts = partsOverride ?? parts;
    const targetUrl = buildProxyUrl(targetParts);
    const issue = inspectProxyDraft(targetParts);
    const desiredEnabled = enabledOverride !== undefined
      ? enabledOverride
      : (pendingEnableRef.current ? true : undefined);
    const targetChanged = targetUrl !== savedUrlRef.current;

    if (storageUnavailable) return;
    if (desiredEnabled === undefined && !targetChanged) {
      if (proxyEnabledRef.current && !targetUrl) {
        setValidationActive(true);
      }
      return;
    }
    if (issue && desiredEnabled !== false) {
      setValidationActive(true);
      setError(issue.code);
      return;
    }
    if (desiredEnabled === true && !targetUrl) {
      setValidationActive(true);
      setError('proxyUrlInvalid');
      return;
    }
    if (desiredEnabled === undefined && proxyEnabledRef.current && !targetUrl) {
      setValidationActive(true);
      setError('proxyUrlInvalid');
      return;
    }
    if (pending.current) {
      queued.current = { enabled: desiredEnabled, url: targetUrl };
      if (inFlight.current) await inFlight.current;
      return;
    }
    let run!: Promise<void>;
    run = (async () => {
      pending.current = true;
      setSaving(true);
      let nextOp: { enabled?: boolean; url: string } | null = { enabled: desiredEnabled, url: targetUrl };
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
            await persistPatch(patch);
            if ('proxyUrl' in patch && typeof patch.proxyUrl === 'string') {
              savedUrlRef.current = patch.proxyUrl;
            }
            if (current.enabled === true || current.enabled === false) {
              setPendingEnable(false);
            }
            setValidationActive(false);
            if (!queued.current && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
              setDraft(null);
            }
          } catch (saveError) {
            if (disablingWithValidChange && (saveError === 'proxy_credentials' || saveError === 'proxy_url')) {
              try {
                await persistPatch({ proxyEnabled: false });
                setPendingEnable(false);
                setValidationActive(false);
                if (!queued.current && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
                  setDraft(null);
                }
              } catch (fallbackError) {
                setError(fallbackError === 'proxy_credentials' ? 'proxyCredentials' : fallbackError === 'proxy_url' ? 'proxyUrlInvalid' : 'proxySaveFailed');
              }
            } else {
              setError(saveError === 'proxy_credentials' ? 'proxyCredentials' : saveError === 'proxy_url' ? 'proxyUrlInvalid' : 'proxySaveFailed');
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
  const flushRef = useRef<() => 'ok' | Promise<'ok'>>(() => 'ok');
  flushRef.current = () => {
    const url = buildProxyUrl(parts);
    if (draft !== null && !inspectProxyDraft(parts) && url && (url !== savedUrlRef.current || pendingEnableRef.current)) {
      return save(pendingEnableRef.current ? true : undefined, parts).then(() => 'ok');
    }
    if (inFlight.current) {
      return inFlight.current.then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function handleToggleCustom(checked: boolean) {
    clickingCheckbox.current = false;
    if (storageUnavailable) return;
    if (checked) {
      const targetUrl = buildProxyUrl(parts);
      const issue = inspectProxyDraft(parts);
      if (!targetUrl) {
        clearAutoSave();
        pendingFocus.current = 'host';
        setPendingEnable(true);
        setValidationActive(false);
        setError(null);
        return;
      }
      if (issue) {
        pendingFocus.current = issue.port && !issue.host ? 'port' : 'host';
        setPendingEnable(true);
        setValidationActive(true);
        setError(issue.code);
        return;
      }
      setPendingEnable(true);
      void save(true, parts);
    } else {
      clearAutoSave();
      setProtocolOpen(false);
      setPendingEnable(false);
      setValidationActive(false);
      setError(null);
      if (preferences.proxyEnabled) {
        void save(false);
      } else if (draft !== null && inspectProxyDraft(draft)) {
        setDraft(null);
      }
    }
  }

  function updateDraft(next: ProxyDraft, scheduleSave = true) {
    draftSeq.current += 1;
    setDraft(next);
    setError(null);
    clearAutoSave();
    const issue = inspectProxyDraft(next);
    const nextUrl = buildProxyUrl(next);
    if (!issue && nextUrl) {
      setValidationActive(false);
    }
    if (!scheduleSave) return;
    if (issue) return;
    if (!nextUrl) return;
    if (nextUrl === savedUrlRef.current && !pendingEnableRef.current) return;
    autoSaveTimer.current = window.setTimeout(() => {
      autoSaveTimer.current = null;
      void latestSaveRef.current(pendingEnableRef.current ? true : undefined, next);
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  function handleHostChange(raw: string) {
    const trimmed = raw.trim();
    const schemeMatch = /^(https?|socks5h?):\/\//i.exec(trimmed);
    if (schemeMatch) {
      updateDraft(parseProxyParts(trimmed));
      return;
    }
    if (!trimmed.includes('[') && !trimmed.includes('@')) {
      const bareHostPort = /^([^/:?\s]+):(\d{1,5})$/.exec(trimmed);
      if (bareHostPort) {
        updateDraft({ protocol: parts.protocol, host: bareHostPort[1], port: bareHostPort[2] });
        return;
      }
    }
    updateDraft({ ...parts, host: raw });
  }

  function handlePortChange(raw: string) {
    const digitsOnly = raw.replace(/\D+/g, '').slice(0, 5);
    updateDraft({ ...parts, port: digitsOnly });
  }

  function selectProtocol(protocol: ProxyProtocol) {
    const next = { ...parts, protocol };
    const nextUrl = buildProxyUrl(next);
    if (nextUrl && !inspectProxyDraft(next)) {
      updateDraft(next, false);
      void save(pendingEnableRef.current ? true : undefined, next);
    } else {
      updateDraft(next, false);
    }
  }

  async function toggleScope(key: keyof ProxyScopes, checked: boolean) {
    if (storageUnavailable) return;
    const nextScopes: ProxyScopes = { ...latestScopesRef.current, [key]: checked };
    latestScopesRef.current = nextScopes;
    setScopeDraft(nextScopes);
    setScopeError(false);
    if (scopeInFlight.current) {
      queuedScopes.current = nextScopes;
      return;
    }
    scopeInFlight.current = true;
    let current: ProxyScopes | null = nextScopes;
    try {
      while (current) {
        const payload = current;
        current = null;
        try {
          await persistPatch({ proxyScopes: payload });
        } catch {
          setScopeError(true);
          setScopeDraft(null);
          queuedScopes.current = null;
          return;
        }
        if (queuedScopes.current) {
          current = queuedScopes.current;
          queuedScopes.current = null;
        }
      }
      setScopeDraft(null);
    } finally {
      scopeInFlight.current = false;
    }
  }

  function handleFieldBlur(relatedTarget: EventTarget | null) {
    if (
      clickingCheckbox.current
      || protocolOpenRef.current
      || relatedTarget === checkbox.current
      || (relatedTarget instanceof Node && serverBar.current?.contains(relatedTarget))
    ) {
      return;
    }
    const issue = inspectProxyDraft(parts);
    if (issue) {
      setValidationActive(true);
      return;
    }
    if (!assembledUrl) {
      if (preferences.proxyEnabled) {
        setValidationActive(true);
      }
      return;
    }
    if ((draft !== null && changed) || pendingEnableRef.current) {
      if (!pending.current) {
        void save(pendingEnableRef.current ? true : undefined, parts);
      }
    }
  }

  function handleInputKeyDown(event: React.KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Enter' && !saving) {
      event.preventDefault();
      const issue = inspectProxyDraft(parts);
      if (issue || !assembledUrl) {
        setValidationActive(true);
        if (issue) setError(issue.code);
        else setError('proxyUrlInvalid');
        return;
      }
      void save(pendingEnableRef.current ? true : undefined, parts);
    } else if (event.key === 'Escape' && !saving) {
      clearAutoSave();
      setDraft(null);
      setValidationActive(false);
      setError(null);
    }
  }

  const controlsDisabled = !isCustomOpen || storageUnavailable;

  return <div className="settings-sections">
    <section aria-labelledby="network-proxy-heading">
      <div className="settings-section-heading clipboard-section-heading" data-setting-key="network.proxyEnabled">
        <h2 id="network-proxy-heading">{t('networkProxyHeading')}</h2>
        {storageUnavailable ? (
          <span className="settings-badge">{t('storageUnavailable')}</span>
        ) : (
          <input
            ref={checkbox}
            id="network-proxy-enabled"
            className="settings-checkbox"
            type="checkbox"
            aria-label={t('useCustomProxy')}
            aria-disabled={saving || undefined}
            aria-describedby={isCustomOpen && feedback ? 'network-proxy-error' : undefined}
            checked={isCustomOpen}
            onMouseDown={() => {
              clickingCheckbox.current = true;
              requestAnimationFrame(() => { clickingCheckbox.current = false; });
            }}
            onChange={(event) => handleToggleCustom(event.target.checked)}
          />
        )}
      </div>
      <div className="clipboard-capture-cards" data-dimmed={controlsDisabled || undefined}>
        <form className="settings-group" onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}>
          <div className="settings-search-row" data-setting-key="network.proxyServer">
            <SettingsField
              label={t('proxyServer')}
              htmlFor="network-proxy-host"
              className="settings-proxy-server-field"
              t={t}
            >
              <div
                ref={serverBar}
                className="settings-proxy-bar"
                data-invalid={isCustomOpen && (hostInvalid || portInvalid) || undefined}
              >
                <SearchableDropdown
                  id="network-proxy-protocol"
                  value={parts.protocol}
                  onChange={(value) => selectProtocol(value as ProxyProtocol)}
                  label={t('proxyProtocol')}
                  items={PROTOCOLS}
                  t={t}
                  side="bottom"
                  align="start"
                  searchable={false}
                  settings
                  disabled={controlsDisabled}
                  menuWidth={124}
                  open={protocolOpen}
                  onOpenChange={setProtocolOpen}
                  triggerClassName="settings-proxy-protocol"
                  showTooltip={false}
                />
                <span className="settings-proxy-divider" aria-hidden="true" />
                <input
                  ref={hostInput}
                  id="network-proxy-host"
                  type="text"
                  className="settings-proxy-host-input"
                  value={parts.host}
                  placeholder="127.0.0.1"
                  disabled={controlsDisabled}
                  readOnly={saving}
                  spellCheck={false}
                  autoComplete="off"
                  aria-label={t('proxyHost')}
                  aria-invalid={isCustomOpen && hostInvalid}
                  aria-describedby={isCustomOpen && feedback ? 'network-proxy-error' : undefined}
                  onChange={(event) => handleHostChange(event.target.value)}
                  onBlur={(event) => handleFieldBlur(event.relatedTarget)}
                  onKeyDown={handleInputKeyDown}
                />
                <span className="settings-proxy-colon" aria-hidden="true">:</span>
                <input
                  ref={portInput}
                  id="network-proxy-port"
                  type="text"
                  inputMode="numeric"
                  maxLength={5}
                  className="settings-proxy-port-input"
                  value={parts.port}
                  placeholder="1082"
                  disabled={controlsDisabled}
                  readOnly={saving}
                  spellCheck={false}
                  autoComplete="off"
                  aria-label={t('proxyPort')}
                  aria-invalid={isCustomOpen && portInvalid}
                  aria-describedby={isCustomOpen && feedback ? 'network-proxy-error' : undefined}
                  onChange={(event) => handlePortChange(event.target.value)}
                  onBlur={(event) => handleFieldBlur(event.relatedTarget)}
                  onKeyDown={handleInputKeyDown}
                />
              </div>
            </SettingsField>
          </div>
          {isCustomOpen && feedback && <p id="network-proxy-error" className="settings-field-note settings-error" role="alert">{t(feedback)}</p>}
          {isCustomOpen && showPendingHint && <p className="settings-field-note" role="status">{t('proxyPendingServer')}</p>}
        </form>

        <div className="settings-group" role="group" aria-label={t('proxyScope')}>
          <div className="settings-search-row" data-setting-key="network.proxyScopeTranslation">
            <SettingsField
              label={t('proxyScopeTranslation')}
              labelId={`${id}-scope-translation-label`}
              t={t}
            >
              <input
                id="network-proxy-scope-translation"
                className="settings-checkbox"
                type="checkbox"
                aria-labelledby={`${id}-scope-translation-label`}
                disabled={controlsDisabled}
                checked={activeScopes.translation}
                onChange={(event) => void toggleScope('translation', event.target.checked)}
              />
            </SettingsField>
          </div>
          <div className="settings-search-row" data-setting-key="network.proxyScopeLinkPreview">
            <SettingsField
              label={t('proxyScopeLinkPreview')}
              labelId={`${id}-scope-link-preview-label`}
              t={t}
            >
              <input
                id="network-proxy-scope-link-preview"
                className="settings-checkbox"
                type="checkbox"
                aria-labelledby={`${id}-scope-link-preview-label`}
                disabled={controlsDisabled}
                checked={activeScopes.linkPreview}
                onChange={(event) => void toggleScope('linkPreview', event.target.checked)}
              />
            </SettingsField>
          </div>
          {isCustomOpen && allScopesDisabled && !scopeError && <p className="settings-field-note" role="status">{t('proxyScopeAllSystem')}</p>}
          {isCustomOpen && scopeError && <p className="settings-field-note settings-error" role="alert">{t('proxySaveFailed')}</p>}
        </div>
      </div>
    </section>
  </div>;
}
