import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ClipboardList, Contrast, Globe, HardDrive, Keyboard, Languages, Moon, Settings2, ShieldCheck, Sun } from 'lucide-react';
import type { ViewProps } from '../App';
import type { AppearanceMode, Locale, ThemeId, WindowPositionMode } from '../shared/contracts';
import { resolveLanguage, type MessageKey } from '../shared/i18n';
import { normalizeThemeId, THEME_PRESETS, themeDisplayName } from '../themes';
import './settings.css';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { ClipboardSettings } from './ClipboardSettings';
import { HistoryStorageSettings } from './HistoryStorageSettings';
import { HotKeySettings } from './HotKeySettings';
import { NetworkSettings } from './NetworkSettings';
import { PrivacySettings } from './PrivacySettings';
import { SettingsModalBeamContext } from './SettingsDialog';
import { SettingsField } from './SettingsField';
import { TranslationSettings } from './TranslationSettings';
import {
  flushSettingsBeforeClose,
  registerSettingsFlush,
} from './autoSave';
import { StorageTaskContext, StorageTaskStore } from './storageTaskState';

const pages = [
  { value: 'general', icon: Settings2 },
  { value: 'clipboard', icon: ClipboardList },
  { value: 'translation', icon: Languages },
  { value: 'shortcuts', icon: Keyboard },
  { value: 'privacy', icon: ShieldCheck },
  { value: 'network', icon: Globe },
  { value: 'storage', icon: HardDrive },
] as const;

type SettingsPage = typeof pages[number]['value'];

function resolveSettingsPage(candidate?: string): SettingsPage {
  if (candidate === 'translationPage') return 'translation';
  if (candidate === 'hotkey' || candidate === 'hotKey') return 'shortcuts';
  return pages.some(({ value }) => value === candidate) ? (candidate as SettingsPage) : 'general';
}

function pageTitleKey(page: SettingsPage): MessageKey {
  switch (page) {
    case 'translation':
      return 'translationPage';
    case 'shortcuts':
      return 'shortcutsPage';
    case 'network':
      return 'networkPage';
    case 'storage':
      return 'storagePage';
    default:
      return page;
  }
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
  const [openDropdown, setOpenDropdown] = useState<'language' | 'appearance' | 'windowPosition' | null>(null);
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
          const label = t(pageTitleKey(value));
          return <button type="button" key={value} aria-label={label} aria-current={page === value ? 'page' : undefined} onClick={() => void switchPage(value, true)}>
            <Icon aria-hidden="true" />
            <span>{label}</span>
          </button>;
        })}
      </nav>
      <footer className="settings-sidebar-footer">Nami 0.1.0</footer>
    </aside>
    <section key={page} className="settings-content" aria-labelledby="settings-page-title">
      <div className="settings-page">
        <header className="settings-page-heading">
          <h1 id="settings-page-title" ref={headingRef} tabIndex={-1}>{t(pageTitleKey(page))}</h1>
        </header>

        {page === 'general' && <div className="settings-sections">
          <section aria-labelledby="settings-app-heading">
            <div className="settings-section-heading">
              <h2 id="settings-app-heading">{t('settingsAppHeading')}</h2>
            </div>
            <div className="settings-group">
              <SettingsField htmlFor="interface-language" label={t('interfaceLanguage')} t={t}>
                {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                  <SearchableDropdown id="interface-language" value={snapshot.locale} onChange={(locale) => void command('locale_set', { locale: locale as Locale })}
                    label={t('interfaceLanguage')} items={[{ code: 'system', name: t('followSystem') }, { code: 'zh-CN', name: '简体中文' }, { code: 'en', name: 'English' }]}
                    open={openDropdown === 'language'} onOpenChange={(open) => setOpenDropdown(open ? 'language' : null)} t={t} side="bottom" searchable={false} settings />}
              </SettingsField>
              <SettingsField label={t('launchAtLogin')} labelId="launch-at-login-label" t={t}>
                {native && snapshot.capabilities.launchAtLogin
                  ? <input id="launch-at-login" type="checkbox" className="settings-checkbox" aria-labelledby="launch-at-login-label" checked={snapshot.launchAtLogin} aria-disabled={savingLaunch || undefined} onChange={(event) => void saveLaunchAtLogin(event.target.checked)} />
                  : <span className="settings-badge">{t('platformUnavailable')}</span>}
              </SettingsField>
              {launchError && <p className="settings-field-note" role="alert">{t('launchAtLoginFailed')}</p>}
              <SettingsField htmlFor="window-position-mode" label={t('windowPosition')} t={t}>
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
              </SettingsField>
            </div>
          </section>

          <section aria-labelledby="settings-appearance-heading">
            <div className="settings-section-heading">
              <h2 id="settings-appearance-heading">{t('appearance')}</h2>
            </div>
            <div className="settings-group">
              <SettingsField htmlFor="interface-appearance" label={t('theme')} t={t}>
                {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                  <div className="settings-theme-controls">
                    <ThemeSwatches activeTheme={activeTheme} locale={snapshot.locale} label={t('themePalette')} onSelect={selectTheme} />
                    <span className="settings-theme-divider" aria-hidden="true" />
                    <SearchableDropdown id="interface-appearance" value={snapshot.appearance ?? 'system'}
                      onChange={(mode) => void command('appearance_set', { mode: mode as AppearanceMode })}
                      label={t('appearance')} items={[
                        { code: 'system', name: t('appearanceSystem'), leading: <Contrast aria-hidden="true" /> },
                        { code: 'light', name: t('appearanceLight'), leading: <Sun aria-hidden="true" /> },
                        { code: 'dark', name: t('appearanceDark'), leading: <Moon aria-hidden="true" /> },
                      ]}
                      open={openDropdown === 'appearance'} onOpenChange={(open) => setOpenDropdown(open ? 'appearance' : null)} t={t} side="bottom" searchable={false} settings />
                  </div>}
              </SettingsField>
            </div>
          </section>
        </div>}

        {page === 'clipboard' && <ClipboardSettings t={t} snapshot={snapshot} command={command} native={native} activity={activity} />}
        {page === 'translation' && <TranslationSettings t={t} snapshot={snapshot} command={command} native={native} />}
        {page === 'shortcuts' && <HotKeySettings t={t} snapshot={snapshot} native={native} />}
        {page === 'privacy' && <PrivacySettings t={t} snapshot={snapshot} command={command} native={native} activity={activity} />}
        {page === 'network' && <NetworkSettings t={t} preferences={snapshot.translationPreferences} native={native} command={command} storageUnavailable={native && Boolean(snapshot.storageError)} />}
        {page === 'storage' && <HistoryStorageSettings t={t} available={canManageRecords} storageUnavailable={Boolean(snapshot.storageError)} locationsAvailable={native && snapshot.capabilities.storageLocations} locationsWritable={native && !snapshot.storageError && snapshot.capabilities.storageLocations} backupAvailable={native && !snapshot.storageError && snapshot.capabilities.localBackup} native={native} canClearSystemClipboard={canManageRecords && snapshot.capabilities.clipboardWrite} clipboardControls={snapshot.clipboardControls} locale={resolveLanguage(snapshot.locale)} activity={activity} />}

        {page === 'shortcuts' && snapshot.shortcutErrors.length > 0 && <p className="settings-callout settings-error" role="alert">{t('shortcutFailed')}</p>}
      </div>
    </section>
  </div></StorageTaskContext.Provider></SettingsModalBeamContext.Provider>;
}
