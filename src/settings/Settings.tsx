import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Check, ClipboardList, HardDrive, Keyboard, Languages, Settings2, ShieldCheck } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  MAX_CLIPBOARD_IMAGE_HEIGHT,
  MIN_CLIPBOARD_IMAGE_HEIGHT,
  normalizeClipboardImageHeight,
  type RecordsOpenFocus,
} from '../shared/clipboardShortcuts';
import type { AppearanceMode, Locale, ThemeId, WindowPositionMode } from '../shared/contracts';
import { resolveLanguage, type Translate } from '../shared/i18n';
import { normalizeThemeId, THEME_PRESETS, themeDisplayName } from '../themes';
import './settings.css';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { HotKeySettings } from './HotKeySettings';
import { ClipboardSettings } from './ClipboardSettings';
import { HistoryStorageSettings } from './HistoryStorageSettings';
import { SettingHintTip } from './SettingHintTip';
import { SettingsModalBeamContext } from './SettingsDialog';
import { TranslationSettings } from './TranslationSettings';
import { flushSettingsBeforeClose, registerSettingsFlush, SETTINGS_AUTO_SAVE_DELAY_MS } from './autoSave';
import { StorageTaskContext, StorageTaskStore } from './storageTaskState';

const pages = [
  { value: 'general', icon: Settings2 },
  { value: 'translationPage', icon: Languages },
  { value: 'clipboard', icon: ClipboardList },
  { value: 'storage', icon: HardDrive },
  { value: 'hotKey', icon: Keyboard },
  { value: 'privacy', icon: ShieldCheck },
] as const;

type SettingsPage = typeof pages[number]['value'];

function resolveSettingsPage(candidate?: string): SettingsPage {
  return pages.some(({ value }) => value === candidate) ? (candidate as SettingsPage) : 'general';
}

const RESTORED_NOTICE_MS = 4000;

function formatNumberRangeNote(
  t: Translate,
  key: 'settingsNumberRangeError' | 'settingsNumberRestored',
  min: number,
  max: number,
) {
  const formatter = new Intl.NumberFormat(t.locale ?? 'en');
  return t(key)
    .replace('{min}', formatter.format(min))
    .replace('{max}', formatter.format(max));
}

function ImageHeightField({ t, savedHeight, available, locale }: {
  t: Translate;
  savedHeight: number;
  available: boolean;
  locale: Locale;
}) {
  const [localSaved, setLocalSaved] = useState(savedHeight);
  const [draft, setDraft] = useState<string | null>(null);
  const [saveFailed, setSaveFailed] = useState(false);
  const [restored, setRestored] = useState(false);
  const saving = useRef(false);
  const pending = useRef<number | null>(null);
  const inFlight = useRef<Promise<void> | null>(null);
  const autoSaveTimer = useRef<number | null>(null);
  const restoreTimer = useRef<number | null>(null);
  const draftSeq = useRef(0);
  const savedRef = useRef(savedHeight);
  useEffect(() => {
    setLocalSaved(savedHeight);
    savedRef.current = savedHeight;
  }, [savedHeight]);

  const trimmed = draft?.trim() ?? '';
  const parsed = /^\d+$/.test(trimmed) ? Number(trimmed) : Number.NaN;
  const valid = Number.isInteger(parsed)
    && parsed >= MIN_CLIPBOARD_IMAGE_HEIGHT
    && parsed <= MAX_CLIPBOARD_IMAGE_HEIGHT;
  const invalid = draft !== null && !valid;

  function clearAutoSave() {
    if (autoSaveTimer.current !== null) {
      window.clearTimeout(autoSaveTimer.current);
      autoSaveTimer.current = null;
    }
  }

  function clearRestored() {
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
    setRestored(false);
  }

  function showRestored() {
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
    }
    setRestored(true);
    restoreTimer.current = window.setTimeout(() => {
      restoreTimer.current = null;
      setRestored(false);
    }, RESTORED_NOTICE_MS);
  }

  useEffect(() => () => {
    clearAutoSave();
    if (restoreTimer.current !== null) {
      window.clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
  }, []);
  useEffect(() => { setSaveFailed(false); }, [locale]);

  async function flushHeight() {
    if (saving.current) {
      if (inFlight.current) await inFlight.current;
      return;
    }
    let task!: Promise<void>;
    task = (async () => {
      saving.current = true;
      try {
        let savedSeq = draftSeq.current;
        while (pending.current !== null) {
          const value = pending.current;
          pending.current = null;
          savedSeq = draftSeq.current;
          if (value === savedRef.current) continue;
          await invoke('records_image_height_set', { height: value });
          savedRef.current = value;
          setLocalSaved(value);
        }
        if (pending.current === null && autoSaveTimer.current === null && draftSeq.current === savedSeq) {
          setDraft(null);
        }
      } catch {
        setSaveFailed(true);
      } finally {
        saving.current = false;
        if (inFlight.current === task) inFlight.current = null;
      }
    })();
    inFlight.current = task;
    await task;
    if (pending.current !== null) await flushHeight();
  }

  const flushRef = useRef<() => 'ok' | Promise<'ok'>>(() => 'ok');
  flushRef.current = () => {
    if (available && draft !== null && valid && parsed !== savedRef.current) {
      clearAutoSave();
      pending.current = parsed;
      return flushHeight().then(() => 'ok');
    }
    if (inFlight.current) {
      return inFlight.current.then(() => 'ok');
    }
    return 'ok';
  };
  useEffect(() => registerSettingsFlush(() => flushRef.current()), []);

  function editHeight(raw: string) {
    draftSeq.current += 1;
    setDraft(raw);
    setSaveFailed(false);
    clearRestored();
    clearAutoSave();
    const nextTrimmed = raw.trim();
    if (!/^\d+$/.test(nextTrimmed)) return;
    const value = Number(nextTrimmed);
    if (!Number.isInteger(value) || value < MIN_CLIPBOARD_IMAGE_HEIGHT || value > MAX_CLIPBOARD_IMAGE_HEIGHT) return;
    if (value === savedRef.current) return;
    autoSaveTimer.current = window.setTimeout(() => {
      autoSaveTimer.current = null;
      pending.current = value;
      void flushHeight();
    }, SETTINGS_AUTO_SAVE_DELAY_MS);
  }

  const noteId = 'clipboard-image-height-note';

  return <>
    <div className="settings-field">
      <div className="settings-shortcut-name">
        <label className="settings-field-content" htmlFor="clipboard-image-height">{t('clipboardImageHeight')}</label>
        <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('clipboardImageHeight'))} text={t('clipboardImageHeightHelp')} />
      </div>
      {available ? <div className="settings-history-limit">
        <input id="clipboard-image-height" type="text" inputMode="numeric" pattern="[0-9]+" maxLength={4} className="settings-text-input"
          value={draft ?? String(localSaved)} aria-invalid={invalid || undefined}
          aria-describedby={invalid || restored ? noteId : undefined}
          aria-description={t('clipboardImageHeightHelp')}
          onFocus={() => { if (restored) clearRestored(); }}
          onChange={(event) => editHeight(event.target.value)}
          onBlur={() => {
            if (draft === null) return;
            clearAutoSave();
            if (!valid) {
              setDraft(null);
              showRestored();
            } else if (parsed === savedRef.current) {
              setDraft(null);
            } else {
              pending.current = parsed;
              void flushHeight();
            }
          }}
          onKeyDown={(event) => {
            if (event.key === 'Escape') {
              clearAutoSave();
              setDraft(null);
              setSaveFailed(false);
              clearRestored();
            } else if (event.key === 'Enter' && valid && parsed !== savedRef.current) {
              event.preventDefault();
              clearAutoSave();
              pending.current = parsed;
              void flushHeight();
            } else if (
              (event.key === 'ArrowUp' || event.key === 'ArrowDown')
              && !event.shiftKey
              && !event.altKey
              && !event.ctrlKey
              && !event.metaKey
            ) {
              event.preventDefault();
              const base = valid ? parsed : savedRef.current;
              const next = Math.min(
                MAX_CLIPBOARD_IMAGE_HEIGHT,
                Math.max(MIN_CLIPBOARD_IMAGE_HEIGHT, base + (event.key === 'ArrowUp' ? 1 : -1)),
              );
              editHeight(String(next));
            }
          }} />
        <span className="settings-input-unit">px</span>
      </div> : <span className="settings-badge">—</span>}
    </div>
    {(invalid || restored) && <p id={noteId} className="settings-field-note" role={invalid ? 'alert' : 'status'}>
      {formatNumberRangeNote(t, invalid ? 'settingsNumberRangeError' : 'settingsNumberRestored', MIN_CLIPBOARD_IMAGE_HEIGHT, MAX_CLIPBOARD_IMAGE_HEIGHT)}
    </p>}
    {saveFailed && <p className="settings-field-note" role="alert">{t('clipboardSettingsSaveFailed')}</p>}
  </>;
}

function nextThemeSwatchIndex(key: string, index: number, count: number): number | null {
  switch (key) {
    case 'ArrowRight':
    case 'ArrowDown':
      return (index + 1) % count;
    case 'ArrowLeft':
    case 'ArrowUp':
      return (index - 1 + count) % count;
    case 'Home':
      return 0;
    case 'End':
      return count - 1;
    default:
      return null;
  }
}

function ThemeSwatches({ activeTheme, locale, label, onSelect }: {
  activeTheme: ThemeId;
  locale: Locale;
  label: string;
  onSelect: (next: ThemeId) => void;
}) {
  const swatchRefs = useRef<(HTMLButtonElement | null)[]>([]);
  return <div className="settings-theme-swatches" role="radiogroup" aria-label={label}>
    {THEME_PRESETS.map((preset, index) => {
      const selected = preset.id === activeTheme;
      const name = themeDisplayName(preset, locale);
      return <button
        key={preset.id}
        ref={(node) => { swatchRefs.current[index] = node; }}
        type="button"
        role="radio"
        className="settings-theme-swatch"
        data-theme-id={preset.id}
        aria-checked={selected}
        aria-label={name}
        title={name}
        tabIndex={selected ? 0 : -1}
        onClick={() => onSelect(preset.id)}
        onKeyDown={(event) => {
          const nextIndex = nextThemeSwatchIndex(event.key, index, THEME_PRESETS.length);
          if (nextIndex === null) return;
          event.preventDefault();
          swatchRefs.current[nextIndex]?.focus();
          onSelect(THEME_PRESETS[nextIndex].id);
        }}
      >
        <span className="settings-theme-swatch-dot" style={{ background: preset.swatchGradient }} aria-hidden="true" />
      </button>;
    })}
  </div>;
}

export function Settings({ t, snapshot, command, native, activity, suppressActivityBeam }: ViewProps) {
  const [page, setPage] = useState<SettingsPage>(() => resolveSettingsPage(snapshot.initialSettingsPage));
  const [openDropdown, setOpenDropdown] = useState<'language' | 'appearance' | 'windowPosition' | 'recordsFocus' | null>(null);
  const [savingLaunch, setSavingLaunch] = useState(false);
  const [launchError, setLaunchError] = useState(false);
  const switchingPage = useRef(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const pendingHeadingFocus = useRef(false);
  const storageTasksRef = useRef<StorageTaskStore | null>(null);
  if (!storageTasksRef.current) storageTasksRef.current = new StorageTaskStore();
  const storageTasks = storageTasksRef.current;
  const pageRef = useRef(page);
  pageRef.current = page;
  const canManageRecords = native && !snapshot.storageError;
  const activeTheme = normalizeThemeId(snapshot.theme);
  function selectTheme(next: ThemeId) {
    if (next === activeTheme) return;
    void command('theme_set', { theme: next });
  }
  useEffect(() => registerSettingsFlush((reason) => {
    if (reason === 'close' && storageTasks.hasBlockingCloseTask(pageRef.current === 'storage')) {
      return 'blocked';
    }
    return 'ok';
  }), [storageTasks]);
  function switchPage(next: SettingsPage, focusHeading = false) {
    if (next === pageRef.current || switchingPage.current) return;
    pendingHeadingFocus.current = focusHeading;
    const result = flushSettingsBeforeClose('navigate');
    if (result === 'ok') { setPage(next); return; }
    if (result === 'blocked') { pendingHeadingFocus.current = false; return; }
    switchingPage.current = true;
    void result.then((outcome) => {
      if (outcome === 'ok') setPage(next);
      else pendingHeadingFocus.current = false;
    }).finally(() => {
      switchingPage.current = false;
    });
  }
  const switchPageRef = useRef(switchPage);
  switchPageRef.current = switchPage;
  useLayoutEffect(() => {
    if (!pendingHeadingFocus.current) return;
    pendingHeadingFocus.current = false;
    headingRef.current?.focus({ preventScroll: true });
  }, [page]);
  useEffect(() => { setOpenDropdown(null); setLaunchError(false); }, [page, snapshot.locale]);
  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    let removeClose: (() => void) | undefined;
    void listen<string>('settings_page_requested', ({ payload }) => {
      if (!disposed) switchPageRef.current(resolveSettingsPage(payload));
    }).then((unlisten) => { if (disposed) unlisten(); else remove = unlisten; }).catch(() => {});
    void listen('settings_before_close', () => {
      if (disposed) return;
      void Promise.resolve(flushSettingsBeforeClose('close')).then((outcome) => {
        void invoke('settings_close_complete', { allowClose: outcome === 'ok' }).catch(() => {});
      });
    }).then((unlisten) => { if (disposed) unlisten(); else removeClose = unlisten; }).catch(() => {});
    return () => { disposed = true; remove?.(); removeClose?.(); };
  }, [native]);

  async function saveLaunchAtLogin(enabled: boolean) {
    if (!native || !snapshot.capabilities.launchAtLogin || savingLaunch) return;
    setSavingLaunch(true);
    setLaunchError(false);
    try { await invoke('launch_at_login_set', { enabled }); }
    catch { setLaunchError(true); }
    finally { setSavingLaunch(false); }
  }

  return <SettingsModalBeamContext.Provider value={suppressActivityBeam}><StorageTaskContext.Provider value={storageTasks}><div className="settings-shell">
    <aside className="settings-sidebar">
      <div className="settings-brand" data-tauri-drag-region>{t('settings')}</div>
      <nav aria-label={t('settings')}>
        {pages.map(({ value, icon: Icon }) => {
          const label = t(value === 'storage' ? 'storagePage' : value);
          return <button type="button" key={value} aria-label={label} aria-current={page === value ? 'page' : undefined} onClick={() => void switchPage(value, true)}><Icon aria-hidden="true" /><span>{label}</span></button>;
        })}
      </nav>
    </aside>
    <section key={page} className="settings-content" aria-labelledby="settings-page-title">
      <div className="settings-page">
        <header className="settings-page-heading"><h1 id="settings-page-title" ref={headingRef} tabIndex={-1}>{t(page === 'storage' ? 'storagePage' : page)}</h1></header>
        {page === 'general' && <section aria-labelledby="settings-personalization">
          <h2 id="settings-personalization">{t('personalization')}</h2>
          <div className="settings-group">
            <div className="settings-field">
              <label className="settings-field-content" htmlFor="interface-language">{t('interfaceLanguage')}</label>
              {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                <SearchableDropdown id="interface-language" value={snapshot.locale} onChange={(locale) => void command('locale_set', { locale: locale as Locale })}
                  label={t('interfaceLanguage')} items={[{ code: 'system', name: t('followSystem') }, { code: 'zh-CN', name: '简体中文' }, { code: 'en', name: 'English' }]}
                  open={openDropdown === 'language'} onOpenChange={(open) => setOpenDropdown(open ? 'language' : null)} t={t} side="bottom" searchable={false} settings />}
            </div>
            <div className="settings-field">
              <span id="launch-at-login-label" className="settings-field-content">{t('launchAtLogin')}</span>
              {native && snapshot.capabilities.launchAtLogin
                ? <input id="launch-at-login" type="checkbox" className="settings-checkbox" aria-labelledby="launch-at-login-label" checked={snapshot.launchAtLogin} aria-disabled={savingLaunch || undefined} onChange={(event) => void saveLaunchAtLogin(event.target.checked)} />
                : <span className="settings-badge">{t('platformUnavailable')}</span>}
            </div>
            {launchError && <p className="settings-field-note" role="alert">{t('launchAtLoginFailed')}</p>}
            <div className="settings-field">
              <label className="settings-field-content" htmlFor="window-position-mode">{t('windowPosition')}</label>
              {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                <SearchableDropdown id="window-position-mode" value={snapshot.windowPositionMode ?? 'lastPosition'}
                  onChange={(mode) => void command('window_position_mode_set', { mode: mode as WindowPositionMode })}
                  label={t('windowPosition')} items={[
                    { code: 'lastPosition', name: t('windowPositionLast') },
                    { code: 'center', name: t('windowPositionCenter') },
                    { code: 'mouse', name: t('windowPositionMouse') },
                    { code: 'cursor', name: t('windowPositionCursor') },
                  ]}
                  open={openDropdown === 'windowPosition'} onOpenChange={(open) => setOpenDropdown(open ? 'windowPosition' : null)} t={t} side="bottom" searchable={false} settings />}
            </div>
            <div className="settings-field">
              <label className="settings-field-content" htmlFor="records-open-focus">{t('recordsOpenFocus')}</label>
              {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                <SearchableDropdown id="records-open-focus" value={snapshot.clipboardControls.recordsOpenFocus ?? 'list'}
                  onChange={(focus) => void command('records_open_focus_set', { focus: focus as RecordsOpenFocus })}
                  label={t('recordsOpenFocus')} items={[{ code: 'search', name: t('recordsFocusSearch') }, { code: 'list', name: t('recordsFocusList') }]}
                  open={openDropdown === 'recordsFocus'} onOpenChange={(open) => setOpenDropdown(open ? 'recordsFocus' : null)} t={t} side="bottom" searchable={false} settings />}
            </div>
            <ImageHeightField t={t} savedHeight={normalizeClipboardImageHeight(snapshot.clipboardControls.imageHeight)} available={canManageRecords} locale={snapshot.locale} />
            <div className="settings-field">
              <label className="settings-field-content" htmlFor="interface-appearance">{t('theme')}</label>
              {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                <div className="settings-theme-controls">
                  <ThemeSwatches activeTheme={activeTheme} locale={snapshot.locale} label={t('themePalette')} onSelect={selectTheme} />
                  <span className="settings-theme-divider" aria-hidden="true" />
                  <SearchableDropdown id="interface-appearance" value={snapshot.appearance ?? 'system'}
                    onChange={(mode) => void command('appearance_set', { mode: mode as AppearanceMode })}
                    label={t('appearance')} items={[
                      { code: 'system', name: t('followSystem') },
                      { code: 'light', name: t('appearanceLight') },
                      { code: 'dark', name: t('appearanceDark') },
                    ]}
                    open={openDropdown === 'appearance'} onOpenChange={(open) => setOpenDropdown(open ? 'appearance' : null)} t={t} side="bottom" searchable={false} settings />
                </div>}
            </div>
          </div>
        </section>}
        {page === 'translationPage' && <TranslationSettings t={t} snapshot={snapshot} command={command} native={native} />}
        {page === 'clipboard' && <ClipboardSettings t={t} snapshot={snapshot} native={native} activity={activity} />}
        {page === 'storage' && <HistoryStorageSettings t={t} available={canManageRecords} storageUnavailable={Boolean(snapshot.storageError)} locationsAvailable={native && snapshot.capabilities.storageLocations} locationsWritable={native && !snapshot.storageError && snapshot.capabilities.storageLocations} backupAvailable={native && !snapshot.storageError && snapshot.capabilities.localBackup} locale={resolveLanguage(snapshot.locale)} activity={activity} />}
        {page === 'hotKey' && <HotKeySettings t={t} snapshot={snapshot} native={native} />}
        {page === 'privacy' && <div className="settings-sections">
          <section aria-labelledby="settings-permission">
            <h2 id="settings-permission">{t('systemPermission')}</h2>
            {snapshot.capabilities.accessibilityPermission ? <div className="settings-group">
              <div className="settings-field">
                <div className="settings-shortcut-name">
                  <span className="settings-field-content">{t('accessibility')}</span>
                  <SettingHintTip label={t('shortcutHintLabel').replace('{title}', t('accessibility'))} text={t('required')} />
                </div>
                <span className="settings-badge">{snapshot.accessibility ? <><Check aria-hidden="true" />{t('granted')}</> : t('notGranted')}</span>
              </div>
              <div className="settings-field settings-permission-actions"><button type="button" className="settings-action" disabled={!native} onClick={() => void command('permission_request')}>{t('requestPermission')}</button><button type="button" className="settings-action" disabled={!native} onClick={() => void command('app_snapshot')}>{t('refreshPermission')}</button></div>
            </div> : <p className="settings-callout">{t('settingsPermissionUnavailable')}</p>}
          </section>
          <section aria-labelledby="settings-data">
            <h2 id="settings-data">{t('settingsDataHandling')}</h2>
            <div className="settings-group">
              {(['settingsDataTranslation', 'settingsDataSelection', 'settingsDataHistory'] as const).map((key) => <div className="settings-field" key={key}><div className="settings-field-content"><span>{t(key)}</span><p>{t(`${key}Detail`)}</p></div></div>)}
            </div>
          </section>
          <div className="version-row"><span>{t('version')}</span><span>0.1.0</span></div>
        </div>}
        {page === 'hotKey' && snapshot.shortcutErrors.length > 0 && <p className="settings-callout settings-error" role="alert">{t('shortcutFailed')}</p>}
      </div>
    </section>
  </div></StorageTaskContext.Provider></SettingsModalBeamContext.Provider>;
}
