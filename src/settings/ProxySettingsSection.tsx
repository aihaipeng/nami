import { useEffect, useId, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Check, LoaderCircle, X } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  defaultProxyScopes,
  type ProxyProbeResult,
  type ProxyScopeKey,
  type ProxyScopes,
  type TranslationPreferences,
} from '../shared/contracts';
import { SearchableDropdown, ServiceMark } from '../shared/SearchableDropdown';
import { translationServices } from '../shared/translationServices';
import { useActionDone } from '../shared/useActionDone';
import { SETTINGS_AUTO_SAVE_DELAY_MS, registerSettingsFlush } from './autoSave';
import { SettingsField } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

type ProxyProtocol = 'http' | 'https' | 'socks5';
type ProxyDraft = { protocol: ProxyProtocol; host: string; port: string };
type ProbeState =
  | { state: 'checking' }
  | { state: 'ok'; latencyMs: number }
  | { state: 'error' };
type ProbeStateMap = Partial<Record<ProxyScopeKey, ProbeState>>;

const PROBE_RESULT_VISIBLE_MS = 3000;

const PROTOCOLS: readonly { code: ProxyProtocol; name: string }[] = [
  { code: 'http', name: 'HTTP' },
  { code: 'https', name: 'HTTPS' },
  { code: 'socks5', name: 'SOCKS5' },
];

const SCOPE_ROWS: readonly {
  key: ProxyScopeKey;
  settingKey: string;
  inputId: string;
  labelKey: 'proxyScopeMicrosoft' | 'proxyScopeGoogle' | 'proxyScopeLinkPreview';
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
    labelKey: 'proxyScopeLinkPreview',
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

function isValidProxyPort(raw: string): boolean {
  const trimmed = raw.trim();
  if (!trimmed) return true;
  if (!/^\d+$/.test(trimmed)) return false;
  const num = Number(trimmed);
  return Number.isInteger(num) && num >= 1 && num <= 65535;
}

function anyScopeEnabled(scopes: ProxyScopes): boolean {
  return scopes.microsoft || scopes.google || scopes.linkPreview;
}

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
      if (afterBracket.startsWith(':') && afterBracket.length > 1) {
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
    if (maybePort) {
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
  if (!host) return '';
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(host)) {
    return port ? `${host}:${port}` : host;
  }
  const formattedHost = host.includes(':') && !host.startsWith('[') && !host.includes('@') && !host.includes('/')
    ? `[${host}]`
    : host;
  return port ? `${parts.protocol}://${formattedHost}:${port}` : `${parts.protocol}://${formattedHost}`;
}

function proxyContainsCredentials(value: string) {
  if (value.includes('@')) return true;
  try {
    const url = new URL(value);
    return Boolean(url.username || url.password);
  } catch {
    return false;
  }
}

export function ProxySettingsSection({ t, preferences, native, command, storageUnavailable = false }: Pick<ViewProps, 't' | 'native' | 'command'> & {
  preferences: TranslationPreferences;
  storageUnavailable?: boolean;
}) {
  const toast = useSettingsToast();
  const id = useId();
  const [draft, setDraft] = useState<ProxyDraft | null>(null);
  const [credentialsError, setCredentialsError] = useState(false);
  const [scopeDraft, setScopeDraft] = useState<ProxyScopes | null>(null);
  const [probeStates, setProbeStates] = useState<ProbeStateMap>({});
  const [saving, setSaving] = useState(false);
  const [importing, setImporting] = useState(false);
  const [protocolOpen, setProtocolOpen] = useState(false);
  const importAction = useActionDone(t.locale);
  const importDone = importAction.doneKey === 'import';

  const serverBar = useRef<HTMLDivElement>(null);
  const importBtn = useRef<HTMLButtonElement>(null);
  const scopeInputs = useRef<Partial<Record<ProxyScopeKey, HTMLInputElement | null>>>({});
  const portInput = useRef<HTMLInputElement>(null);
  const clickingScope = useRef(false);
  const clickingImport = useRef(false);
  const pending = useRef(false);
  const inFlight = useRef<Promise<boolean> | null>(null);
  const queued = useRef<{ url?: string; scopes?: ProxyScopes } | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const probeClearTimers = useRef<Partial<Record<ProxyScopeKey, number>>>({});
  const draftSeq = useRef(0);
  const serverEpoch = useRef(0);
  const probeSeq = useRef<Record<ProxyScopeKey, number>>({ microsoft: 0, google: 0, linkPreview: 0 });
  const needsScopeReset = useRef(false);
  const unmounted = useRef(false);
  const savedUrlRef = useRef(preferences.proxyUrl);
  savedUrlRef.current = preferences.proxyUrl;
  const protocolOpenRef = useRef(protocolOpen);
  protocolOpenRef.current = protocolOpen;

  const storedScopes = preferences.proxyScopes ?? defaultProxyScopes;
  const activeScopes = scopeDraft ?? storedScopes;
  const latestScopesRef = useRef(activeScopes);
  latestScopesRef.current = activeScopes;

  const savedParts = parseProxyParts(preferences.proxyUrl);
  const parts = draft ?? savedParts;
  const assembledUrl = buildProxyUrl(parts);
  const changed = assembledUrl !== preferences.proxyUrl;
  const hasHost = Boolean(parts.host.trim());
  const hasCredentials = Boolean(assembledUrl) && proxyContainsCredentials(assembledUrl);
  const portInvalid = !isValidProxyPort(parts.port);
  const credentialsInvalid = hasCredentials || credentialsError;
  const canEnableScopes = !storageUnavailable && hasHost && !hasCredentials && !portInvalid;

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  function clearProbeTimer(key: ProxyScopeKey) {
    const timer = probeClearTimers.current[key];
    if (timer !== undefined) {
      window.clearTimeout(timer);
      delete probeClearTimers.current[key];
    }
  }

  function clearAllProbeTimers() {
    for (const key of Object.keys(probeClearTimers.current) as ProxyScopeKey[]) {
      clearProbeTimer(key);
    }
  }

  function clearProbeState(key: ProxyScopeKey) {
    setProbeStates((prev) => {
      if (!prev[key]) return prev;
      const next = { ...prev };
      delete next[key];
      return next;
    });
  }

  function scheduleProbeClear(key: ProxyScopeKey, epoch: number, seq: number) {
    clearProbeTimer(key);
    probeClearTimers.current[key] = window.setTimeout(() => {
      delete probeClearTimers.current[key];
      if (unmounted.current || serverEpoch.current !== epoch || probeSeq.current[key] !== seq) return;
      clearProbeState(key);
    }, PROBE_RESULT_VISIBLE_MS);
  }

  function flashImportDone() {
    importAction.run('import', () => true);
  }

  useEffect(() => {
    unmounted.current = false;
    return () => {
      unmounted.current = true;
      clearAutoSave();
      clearAllProbeTimers();
    };
  }, []);

  useEffect(() => {
    setProtocolOpen(false);
  }, [t.locale]);

  async function persistPatch(patch: Record<string, unknown>) {
    if (native) await invoke('translation_preferences_set', patch);
    else await command('translation_preferences_set', patch);
  }

  async function runProbe(scope: ProxyScopeKey, proxyUrl: string): Promise<ProxyProbeResult> {
    if (native) {
      try {
        return await invoke<ProxyProbeResult>('proxy_probe', { scope, proxyUrl });
      } catch {
        return { ok: false };
      }
    }
    try {
      const parsed = new URL(proxyUrl);
      const schemeOk = parsed.protocol === 'http:' || parsed.protocol === 'https:' || parsed.protocol === 'socks5:' || parsed.protocol === 'socks5h:';
      return schemeOk && Boolean(parsed.hostname) ? { ok: true, latencyMs: 12 } : { ok: false };
    } catch {
      return { ok: false };
    }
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
                if (current.url === '') {
                  latestScopesRef.current = defaultProxyScopes;
                  setScopeDraft(null);
                }
                if (!queued.current && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
                  setDraft(null);
                }
              }
              if (current.scopes !== undefined) {
                needsScopeReset.current = false;
                if (!queued.current?.scopes) {
                  setScopeDraft(null);
                }
              }
            } catch (saveError) {
              lastSucceeded = false;
              if (current.url !== undefined && saveError === 'proxy_credentials') {
                setCredentialsError(true);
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

  async function saveUrl(partsOverride?: ProxyDraft) {
    clearAutoSave();
    if (storageUnavailable) return;
    const targetParts = partsOverride ?? parts;
    const targetUrl = buildProxyUrl(targetParts);
    if (targetUrl && proxyContainsCredentials(targetUrl)) {
      setCredentialsError(true);
      return;
    }
    if (!isValidProxyPort(targetParts.port)) {
      return;
    }
    const urlChanged = targetUrl !== savedUrlRef.current;
    const resetScopes = needsScopeReset.current || !targetUrl;
    if (!urlChanged && !resetScopes) return;
    if (resetScopes) {
      latestScopesRef.current = defaultProxyScopes;
      setScopeDraft(defaultProxyScopes);
    }
    await runQueued({
      ...(urlChanged ? { url: targetUrl } : {}),
      ...(resetScopes ? { scopes: defaultProxyScopes } : {}),
    });
  }

  const latestSaveRef = useRef(saveUrl);
  latestSaveRef.current = saveUrl;
  const flushRef = useRef<() => 'ok' | Promise<'ok'>>(() => 'ok');
  flushRef.current = () => {
    const url = buildProxyUrl(parts);
    const hasCreds = Boolean(url) && proxyContainsCredentials(url);
    if (draft !== null && !hasCreds && isValidProxyPort(parts.port) && (url !== savedUrlRef.current || needsScopeReset.current)) {
      return saveUrl(parts).then(() => 'ok');
    }
    if (inFlight.current) {
      return inFlight.current.then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function updateDraft(next: ProxyDraft, scheduleSave = true) {
    draftSeq.current += 1;
    serverEpoch.current += 1;
    setDraft(next);
    setCredentialsError(false);
    importAction.clear('import');
    clearAllProbeTimers();
    setProbeStates({});
    clearAutoSave();

    const nextUrl = buildProxyUrl(next);
    const urlChanged = nextUrl !== savedUrlRef.current;
    if (anyScopeEnabled(latestScopesRef.current) || !nextUrl) {
      latestScopesRef.current = defaultProxyScopes;
      setScopeDraft(defaultProxyScopes);
      needsScopeReset.current = true;
    }

    if (!scheduleSave || (nextUrl && proxyContainsCredentials(nextUrl)) || !isValidProxyPort(next.port)) return;
    if (!urlChanged && !needsScopeReset.current) return;
    autoSaveTimer.current = window.setTimeout(() => {
      autoSaveTimer.current = null;
      void latestSaveRef.current(next);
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
        portInput.current?.focus({ preventScroll: true });
        return;
      }
    }
    updateDraft({ ...parts, host: raw });
  }

  function handlePortChange(raw: string) {
    updateDraft({ ...parts, port: raw });
  }

  function handleHostKeyDown(event: React.KeyboardEvent<HTMLInputElement>) {
    if (
      event.key === ':'
      && !event.metaKey
      && !event.ctrlKey
      && !event.altKey
      && parts.host.trim().length > 0
      && !parts.host.includes(':')
      && !parts.host.includes('[')
      && !parts.host.includes('@')
      && !parts.host.includes('://')
    ) {
      event.preventDefault();
      portInput.current?.focus({ preventScroll: true });
      portInput.current?.select();
      return;
    }
    handleInputKeyDown(event);
  }

  function selectProtocol(protocol: ProxyProtocol) {
    if (protocol === parts.protocol) return;
    const next = { ...parts, protocol };
    const nextUrl = buildProxyUrl(next);
    updateDraft(next, false);
    if (!(nextUrl && proxyContainsCredentials(nextUrl)) && (nextUrl !== savedUrlRef.current || needsScopeReset.current)) {
      void saveUrl(next);
    }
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
    clearAutoSave();
    const importedParts = parseProxyParts(trimmed);
    const importedUrl = buildProxyUrl(importedParts);
    if (importedUrl && proxyContainsCredentials(importedUrl)) {
      toast.error(t('proxySystemCredentialsUnsupported'));
      return;
    }
    if (!importedUrl) {
      toast.error(t('proxySystemNotFound'));
      return;
    }
    draftSeq.current += 1;
    const urlChanged = importedUrl !== savedUrlRef.current;
    if (urlChanged) {
      serverEpoch.current += 1;
      clearAllProbeTimers();
      setProbeStates({});
      setDraft(importedParts);
      if (anyScopeEnabled(latestScopesRef.current)) {
        latestScopesRef.current = defaultProxyScopes;
        setScopeDraft(defaultProxyScopes);
        needsScopeReset.current = true;
      }
      const saved = await runQueued({
        url: importedUrl,
        ...(needsScopeReset.current ? { scopes: defaultProxyScopes } : {}),
      });
      if (!unmounted.current && saved) flashImportDone();
      return;
    }
    setDraft(null);
    if (needsScopeReset.current) {
      const saved = await runQueued({ scopes: defaultProxyScopes });
      if (!unmounted.current && saved) flashImportDone();
      return;
    }
    flashImportDone();
  }

  async function toggleScope(key: ProxyScopeKey, checked: boolean) {
    clickingScope.current = false;
    if (storageUnavailable) return;

    if (!checked) {
      clearAutoSave();
      clearProbeTimer(key);
      probeSeq.current[key] += 1;
      clearProbeState(key);
      const nextScopes: ProxyScopes = { ...latestScopesRef.current, [key]: false };
      latestScopesRef.current = nextScopes;
      setScopeDraft(nextScopes);
      const urlChanged = assembledUrl !== savedUrlRef.current && !hasCredentials;
      await runQueued({
        ...(urlChanged ? { url: assembledUrl } : {}),
        scopes: nextScopes,
      });
      return;
    }

    if (!canEnableScopes) return;
    clearAutoSave();
    clearProbeTimer(key);
    const myServerEpoch = serverEpoch.current;
    const myProbeSeq = ++probeSeq.current[key];
    const probeUrl = assembledUrl;
    setProbeStates((prev) => ({ ...prev, [key]: { state: 'checking' } }));

    const result = await runProbe(key, probeUrl);
    if (unmounted.current || serverEpoch.current !== myServerEpoch || probeSeq.current[key] !== myProbeSeq) {
      return;
    }

    if (!result.ok) {
      setProbeStates((prev) => ({ ...prev, [key]: { state: 'error' } }));
      scheduleProbeClear(key, myServerEpoch, myProbeSeq);
      if (probeUrl !== savedUrlRef.current) {
        void runQueued({
          url: probeUrl,
          ...(needsScopeReset.current ? { scopes: latestScopesRef.current } : {}),
        });
      }
      return;
    }

    const nextScopes: ProxyScopes = { ...latestScopesRef.current, [key]: true };
    latestScopesRef.current = nextScopes;
    setScopeDraft(nextScopes);
    const urlChanged = probeUrl !== savedUrlRef.current;
    const saved = await runQueued({
      ...(urlChanged ? { url: probeUrl } : {}),
      scopes: nextScopes,
    });
    if (unmounted.current || serverEpoch.current !== myServerEpoch || probeSeq.current[key] !== myProbeSeq) {
      return;
    }
    if (saved) {
      setProbeStates((prev) => ({ ...prev, [key]: { state: 'ok', latencyMs: result.latencyMs ?? 1 } }));
      scheduleProbeClear(key, myServerEpoch, myProbeSeq);
    } else {
      clearProbeState(key);
    }
  }

  function handleFieldBlur(relatedTarget: EventTarget | null) {
    const isScopeInput = relatedTarget !== null && SCOPE_ROWS.some((row) => scopeInputs.current[row.key] === relatedTarget);
    if (
      clickingScope.current
      || clickingImport.current
      || protocolOpenRef.current
      || isScopeInput
      || relatedTarget === importBtn.current
      || (relatedTarget instanceof Node && serverBar.current?.contains(relatedTarget))
    ) {
      return;
    }
    if (hasCredentials) {
      setCredentialsError(true);
      return;
    }
    if (draft !== null && (changed || needsScopeReset.current) && !pending.current) {
      void saveUrl(parts);
    }
  }

  function handleInputKeyDown(event: React.KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Enter' && !saving) {
      event.preventDefault();
      if (hasCredentials) {
        setCredentialsError(true);
        return;
      }
      void saveUrl(parts);
    } else if (event.key === 'Escape' && !saving) {
      if (draft !== null || credentialsError || needsScopeReset.current) {
        event.preventDefault();
        event.stopPropagation();
      }
      clearAutoSave();
      importAction.clear('import');
      clearAllProbeTimers();
      serverEpoch.current += 1;
      needsScopeReset.current = false;
      setDraft(null);
      setScopeDraft(null);
      setProbeStates({});
      setCredentialsError(false);
    }
  }

  function renderProbeStatus(key: ProxyScopeKey) {
    const probe = probeStates[key];
    if (!probe) return undefined;
    if (probe.state === 'checking') {
      return <span className="settings-proxy-probe" data-state="checking" role="status">
        <LoaderCircle aria-hidden="true" />
        <span>{t('proxyProbeChecking')}</span>
      </span>;
    }
    if (probe.state === 'ok') {
      return <span className="settings-proxy-probe" data-state="ok" role="status">
        <Check aria-hidden="true" />
        <span>{`${probe.latencyMs} ms`}</span>
      </span>;
    }
    return <span className="settings-proxy-probe" data-state="error" role="status">
      <X aria-hidden="true" />
      <span>{t('proxyProbeUnreachable')}</span>
    </span>;
  }

  return <section aria-labelledby="network-proxy-heading">
    <div className="settings-section-heading">
      <h2 id="network-proxy-heading">{t('networkProxyHeading')}</h2>
      {storageUnavailable && <span className="settings-badge">{t('storageUnavailable')}</span>}
    </div>
    <form className="settings-group" onSubmit={(event) => {
      event.preventDefault();
      void saveUrl();
    }}>
      <div className="settings-search-row" data-setting-key="system.proxyServer">
        <SettingsField
          label={t('proxyServer')}
          subtitle={t(credentialsInvalid ? 'proxyManualCredentialsUnsupported' : portInvalid ? 'proxyInvalidPort' : 'proxyServerResetHint')}
          htmlFor="network-proxy-host"
          className="settings-proxy-server-field"
          dimmed={storageUnavailable}
        >
          <div className="settings-proxy-server-controls">
            <div
              ref={serverBar}
              className="settings-proxy-bar"
              data-invalid={(credentialsInvalid || portInvalid) || undefined}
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
                disabled={storageUnavailable}
                menuWidth={124}
                open={protocolOpen}
                onOpenChange={setProtocolOpen}
                triggerClassName="settings-proxy-protocol"
                showTooltip={false}
              />
              <span className="settings-proxy-divider" aria-hidden="true" />
              <input
                id="network-proxy-host"
                type="text"
                className="settings-proxy-host-input"
                value={parts.host}
                placeholder="127.0.0.1"
                disabled={storageUnavailable}
                spellCheck={false}
                autoComplete="off"
                aria-label={t('proxyHost')}
                aria-invalid={credentialsInvalid}
                onChange={(event) => handleHostChange(event.target.value)}
                onBlur={(event) => handleFieldBlur(event.relatedTarget)}
                onKeyDown={handleHostKeyDown}
              />
              <span className="settings-proxy-colon" aria-hidden="true">:</span>
              <input
                ref={portInput}
                id="network-proxy-port"
                type="text"
                inputMode="numeric"
                className="settings-proxy-port-input"
                value={parts.port}
                placeholder="1082"
                disabled={storageUnavailable}
                spellCheck={false}
                autoComplete="off"
                aria-label={t('proxyPort')}
                aria-invalid={portInvalid || undefined}
                onChange={(event) => handlePortChange(event.target.value)}
                onBlur={(event) => handleFieldBlur(event.relatedTarget)}
                onKeyDown={handleInputKeyDown}
              />
            </div>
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
        </SettingsField>
      </div>

      {SCOPE_ROWS.map((row) => {
        const probe = probeStates[row.key];
        const checking = probe?.state === 'checking';
        const rowDisabled = !canEnableScopes || checking;
        const checked = canEnableScopes && (checking || activeScopes[row.key]);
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
            status={renderProbeStatus(row.key)}
            dimmed={!canEnableScopes}
          >
            <input
              ref={(element) => {
                scopeInputs.current[row.key] = element;
              }}
              id={row.inputId}
              className="settings-checkbox"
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
