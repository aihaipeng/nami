import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { ClipboardList, Contrast, Globe, HardDrive, Keyboard, Languages, Moon, Search, Settings2, ShieldCheck, Sun, X } from 'lucide-react';
import type { ViewProps } from '../App';
import type { AppearanceMode, Locale, ThemeId, WindowPositionMode } from '../shared/contracts';
import { resolveLanguage } from '../shared/i18n';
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
import {
  searchSettingsIndex,
  SETTINGS_SEARCH_ENTRIES,
  settingsPageTitleKey,
  type SettingsPageId,
  type SettingsSearchResult,
} from './settingsSearchIndex';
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

type SettingsPage = SettingsPageId;

function resolveSettingsPage(candidate?: string): SettingsPage {
  if (candidate === 'translationPage') return 'translation';
  if (candidate === 'hotkey' || candidate === 'hotKey') return 'shortcuts';
  return pages.some(({ value }) => value === candidate) ? (candidate as SettingsPage) : 'general';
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
  const searchListId = useId();
  const [page, setPage] = useState<SettingsPage>(() => resolveSettingsPage(snapshot.initialSettingsPage));
  const [openDropdown, setOpenDropdown] = useState<'language' | 'appearance' | 'windowPosition' | null>(null);
  const [savingLaunch, setSavingLaunch] = useState(false);
  const [launchError, setLaunchError] = useState(false);
  const [savingMenuBar, setSavingMenuBar] = useState(false);
  const [menuBarError, setMenuBarError] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [activeResultIndex, setActiveResultIndex] = useState(0);
  const switchingPage = useRef(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const pendingHeadingFocus = useRef(false);
  const pendingSearchTarget = useRef<string | null>(null);
  const highlightTimer = useRef<number | null>(null);
  const highlightedNode = useRef<HTMLElement | null>(null);
  const storageTasksRef = useRef<StorageTaskStore | null>(null);
  if (!storageTasksRef.current) storageTasksRef.current = new StorageTaskStore();
  const storageTasks = storageTasksRef.current;
  const pageRef = useRef(page);
  pageRef.current = page;
  const canManageRecords = native && !snapshot.storageError;
  const activeTheme = normalizeThemeId(snapshot.theme);
  const isMac = snapshot.capabilities.platform === 'macos';
  const searchResults = useMemo(() => searchSettingsIndex(searchQuery, t), [searchQuery, t]);

  function clearSearchHighlight() {
    if (highlightTimer.current !== null) {
      window.clearTimeout(highlightTimer.current);
      highlightTimer.current = null;
    }
    if (highlightedNode.current) {
      delete highlightedNode.current.dataset.searchHighlight;
      highlightedNode.current = null;
    }
  }

  function revealSettingKey(key: string) {
    const nodes = Array.from(document.querySelectorAll<HTMLElement>('[data-setting-key]'));
    let target = nodes.find((node) => node.dataset.settingKey === key);
    if (!target) {
      const parentKey = SETTINGS_SEARCH_ENTRIES.find((entry) => entry.key === key)?.parentKey;
      if (parentKey) target = nodes.find((node) => node.dataset.settingKey === parentKey);
    }
    if (!target) return;
    clearSearchHighlight();
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    target.scrollIntoView({ block: 'center', behavior: reduced ? 'auto' : 'smooth' });
    const control = target.querySelector<HTMLElement>(
      'input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled), [tabindex]:not([tabindex="-1"])',
    );
    control?.focus({ preventScroll: true });
    target.dataset.searchHighlight = 'true';
    highlightedNode.current = target;
    highlightTimer.current = window.setTimeout(clearSearchHighlight, 1800);
  }

  useEffect(() => () => clearSearchHighlight(), []);

  useEffect(() => {
    setActiveResultIndex(0);
  }, [searchQuery]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (event.altKey || event.shiftKey) return;
      const primary = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      if (!primary) return;
      if (event.code !== 'KeyF' && event.key.toLowerCase() !== 'f') return;
      if (document.querySelector('dialog[open]') || document.querySelector('[data-recording]')) return;
      event.preventDefault();
      searchInputRef.current?.focus({ preventScroll: true });
      searchInputRef.current?.select();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isMac]);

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

  function switchPage(next: SettingsPage, focusHeading = false, searchTargetKey: string | null = null) {
    if (next === pageRef.current) {
      if (searchTargetKey) revealSettingKey(searchTargetKey);
      return;
    }
    if (switchingPage.current) return;
    const clearPendingTarget = () => {
      pendingHeadingFocus.current = false;
      pendingSearchTarget.current = null;
    };
    pendingHeadingFocus.current = searchTargetKey ? false : focusHeading;
    pendingSearchTarget.current = searchTargetKey;
    const result = flushSettingsBeforeClose('navigate');
    if (result === 'ok') { setPage(next); return; }
    if (result === 'blocked') {
      clearPendingTarget();
      return;
    }
    switchingPage.current = true;
    void result.then((outcome) => {
      if (outcome === 'ok') setPage(next);
      else clearPendingTarget();
    }).finally(() => {
      switchingPage.current = false;
    });
  }

  const switchPageRef = useRef(switchPage);
  switchPageRef.current = switchPage;

  useLayoutEffect(() => {
    const targetKey = pendingSearchTarget.current;
    if (targetKey) {
      pendingSearchTarget.current = null;
      pendingHeadingFocus.current = false;
      revealSettingKey(targetKey);
      return;
    }
    if (!pendingHeadingFocus.current) return;
    pendingHeadingFocus.current = false;
    headingRef.current?.focus({ preventScroll: true });
  }, [page]);

  function selectSearchResult(item: SettingsSearchResult) {
    switchPage(item.page, false, item.key);
  }

  useEffect(() => { setOpenDropdown(null); setLaunchError(false); setMenuBarError(false); }, [page, snapshot.locale]);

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

  async function saveShowInMenuBar(visible: boolean) {
    if (!native || !snapshot.capabilities.menuBarToggle || snapshot.storageError || savingMenuBar) return;
    setSavingMenuBar(true);
    setMenuBarError(false);
    try { await invoke('show_in_menu_bar_set', { visible }); }
    catch { setMenuBarError(true); }
    finally { setSavingMenuBar(false); }
  }

  function renderShowInMenuBarControl() {
    if (!native || !snapshot.capabilities.menuBarToggle) {
      return <span className="settings-badge">{t('platformUnavailable')}</span>;
    }
    if (snapshot.storageError) {
      return <span className="settings-badge">{t('storageUnavailable')}</span>;
    }
    return <input
      id="show-in-menu-bar"
      type="checkbox"
      className="settings-checkbox"
      aria-labelledby="show-in-menu-bar-label"
      checked={snapshot.showInMenuBar}
      aria-disabled={savingMenuBar || undefined}
      onChange={(event) => void saveShowInMenuBar(event.target.checked)}
    />;
  }

  const hasSearchQuery = searchQuery.trim().length > 0;
  const hasSearchResults = hasSearchQuery && searchResults.length > 0;
  const clampedActiveResult = searchResults.length > 0 ? Math.min(activeResultIndex, searchResults.length - 1) : 0;
  const searchShortcut = isMac ? '⌘F' : 'Ctrl+F';
  const searchLabel = t('settingsSearchShortcutHint').replace('{shortcut}', searchShortcut);

  return <SettingsModalBeamContext.Provider value={suppressActivityBeam}><StorageTaskContext.Provider value={storageTasks}><div className="settings-shell">
    <aside className="settings-sidebar">
      <div className="settings-brand" data-tauri-drag-region>{t('settings')}</div>
      <div className="settings-search-box">
        <Search className="settings-search-icon" aria-hidden="true" />
        <input
          ref={searchInputRef}
          type="search"
          className="settings-search-input"
          value={searchQuery}
          placeholder={t('settingsSearchPlaceholder')}
          aria-label={searchLabel}
          aria-controls={hasSearchResults ? searchListId : undefined}
          aria-activedescendant={hasSearchResults ? `${searchListId}-${clampedActiveResult}` : undefined}
          spellCheck={false}
          autoComplete="off"
          onChange={(event) => setSearchQuery(event.target.value)}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing || event.keyCode === 229) return;
            if (event.key === 'Escape' && searchQuery) {
              event.preventDefault();
              event.stopPropagation();
              setSearchQuery('');
              return;
            }
            if (searchResults.length === 0) return;
            if (event.key === 'ArrowDown') {
              event.preventDefault();
              setActiveResultIndex((prev) => (prev + 1) % searchResults.length);
            } else if (event.key === 'ArrowUp') {
              event.preventDefault();
              setActiveResultIndex((prev) => (prev - 1 + searchResults.length) % searchResults.length);
            } else if (event.key === 'Enter') {
              event.preventDefault();
              selectSearchResult(searchResults[clampedActiveResult] ?? searchResults[0]);
            }
          }}
        />
        {searchQuery && <button
          type="button"
          className="settings-search-clear"
          aria-label={t('clearSearch')}
          onClick={() => {
            setSearchQuery('');
            searchInputRef.current?.focus({ preventScroll: true });
          }}
        >
          <X aria-hidden="true" />
        </button>}
      </div>
      {hasSearchQuery && (hasSearchResults
        ? <div id={searchListId} className="settings-search-results" role="listbox" aria-label={t('settingsSearchResults')}>
            {searchResults.map((item, index) => <button
              key={item.key}
              id={`${searchListId}-${index}`}
              type="button"
              role="option"
              className="settings-search-result"
              aria-selected={index === clampedActiveResult}
              onMouseEnter={() => setActiveResultIndex(index)}
              onClick={() => selectSearchResult(item)}
            >
              <span className="settings-search-result-title">{item.title}</span>
              <span className="settings-search-result-meta">{item.pageTitle} · {item.sectionTitle}</span>
            </button>)}
          </div>
        : <p className="settings-search-empty" role="status">{t('settingsSearchEmpty')}</p>)}
      <nav aria-label={t('settings')}>
        {pages.map(({ value, icon: Icon }) => {
          const label = t(settingsPageTitleKey(value));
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
        <h1 id="settings-page-title" ref={headingRef} tabIndex={-1} className="sr-only">{t(settingsPageTitleKey(page))}</h1>

        {page === 'general' && <div className="settings-sections">
          <section aria-labelledby="settings-app-heading">
            <div className="settings-section-heading">
              <h2 id="settings-app-heading">{t('settingsAppHeading')}</h2>
            </div>
            <div className="settings-group">
              <div className="settings-search-row" data-setting-key="general.locale">
                <SettingsField htmlFor="interface-language" label={t('interfaceLanguage')} t={t}>
                  {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                    <SearchableDropdown id="interface-language" value={snapshot.locale} onChange={(locale) => void command('locale_set', { locale: locale as Locale })}
                      label={t('interfaceLanguage')} items={[{ code: 'en', name: 'English' }, { code: 'zh-CN', name: '简体中文' }]}
                      open={openDropdown === 'language'} onOpenChange={(open) => setOpenDropdown(open ? 'language' : null)} t={t} side="bottom" searchable={false} settings />}
                </SettingsField>
              </div>
              <div className="settings-search-row" data-setting-key="general.launchAtLogin">
                <SettingsField label={t('launchAtLogin')} labelId="launch-at-login-label" t={t}>
                  {native && snapshot.capabilities.launchAtLogin
                    ? <input id="launch-at-login" type="checkbox" className="settings-checkbox" aria-labelledby="launch-at-login-label" checked={snapshot.launchAtLogin} aria-disabled={savingLaunch || undefined} onChange={(event) => void saveLaunchAtLogin(event.target.checked)} />
                    : <span className="settings-badge">{t('platformUnavailable')}</span>}
                </SettingsField>
              </div>
              {launchError && <p className="settings-field-note" role="alert">{t('launchAtLoginFailed')}</p>}
              <div className="settings-search-row" data-setting-key="general.showInMenuBar">
                <SettingsField label={t('showInMenuBar')} labelId="show-in-menu-bar-label" t={t}>
                  {renderShowInMenuBarControl()}
                </SettingsField>
              </div>
              {menuBarError && <p className="settings-field-note" role="alert">{t('showInMenuBarFailed')}</p>}
              <div className="settings-search-row" data-setting-key="general.windowPosition">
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
            </div>
          </section>

          <section aria-labelledby="settings-appearance-heading">
            <div className="settings-section-heading">
              <h2 id="settings-appearance-heading">{t('appearance')}</h2>
            </div>
            <div className="settings-group">
              <div className="settings-search-row" data-setting-key="general.theme">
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
