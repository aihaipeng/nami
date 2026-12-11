import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  AlertTriangle,
  ClipboardList,
  Contrast,
  HardDrive,
  Info,
  Keyboard,
  Languages,
  Moon,
  Search,
  Settings2,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  X,
} from 'lucide-react';
import type { ViewProps } from '../App';
import type { AppearanceMode, Locale, ThemeId } from '../shared/contracts';
import { resolveLanguage } from '../shared/i18n';
import { normalizeThemeId, THEME_PRESETS, themeDisplayName } from '../themes';
import './settings.css';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { BackupSettings, LogFolderSettings } from './BackupSettings';
import { ClipboardOptionsCacheContext, type ClipboardOptionsCache } from './ClipboardOptions';
import { ClipboardCapturePrivacySections, ClipboardSettings } from './ClipboardSettings';
import { HistoryStorageSettings } from './HistoryStorageSettings';
import { HotKeySettings, type ShortcutReferenceGroup, type ShortcutReferenceRequest } from './HotKeySettings';
import { ProxySettingsSection } from './ProxySettingsSection';
import { SettingsModalBeamContext } from './SettingsDialog';
import { SettingsField } from './SettingsField';
import { SettingsToastHost, SettingsToastProvider, useSettingsToast } from './SettingsToast';
import { SystemPermissionsSection } from './SystemPermissionsSection';
import { TranslationSettings } from './TranslationSettings';
import {
  flushSettingsBeforeClose,
  registerSettingsFlush,
} from './autoSave';
import {
  searchSettingsGrouped,
  SETTINGS_SEARCH_ENTRIES,
  settingsPageTitleKey,
  type SettingsPageId,
  type SettingsSearchResult,
} from './settingsSearchIndex';
import { StorageTaskContext, StorageTaskStore } from './storageTaskState';

const FALLBACK_APP_VERSION = '0.1.0';
const PROJECT_GITHUB_URL = 'https://github.com/aihaipeng/nami';
const SEARCH_HIGHLIGHT_MS = 2000;
const HEADER_TITLE_SCROLL_THRESHOLD = 18;
const PERMISSION_POLL_INTERVAL_MS = 2000;

const pageGroups = [
  [{ value: 'general', icon: Settings2 }],
  [
    { value: 'clipboard', icon: ClipboardList },
    { value: 'capture', icon: ShieldCheck },
    { value: 'storage', icon: HardDrive },
    { value: 'translation', icon: Languages },
  ],
  [
    { value: 'shortcuts', icon: Keyboard },
    { value: 'advanced', icon: SlidersHorizontal },
    { value: 'about', icon: Info },
  ],
] as const;

const pages = pageGroups.flat();

type SettingsPage = SettingsPageId;

const PAGE_ICON_MAP = Object.fromEntries(pages.map(({ value, icon }) => [value, icon])) as Record<SettingsPage, (typeof pages)[number]['icon']>;

type FlatSearchItem =
  | { kind: 'page'; key: string; page: SettingsPage; title: string }
  | { kind: 'item'; key: string; page: SettingsPage; result: SettingsSearchResult };

type ResolvedSettingsTarget = {
  page: SettingsPage;
  revealKey?: string | null;
};

function resolveSettingsTarget(candidate?: string): ResolvedSettingsTarget {
  if (candidate === 'translationPage') return { page: 'translation' };
  if (candidate === 'hotkey' || candidate === 'hotKey') return { page: 'shortcuts' };
  if (candidate === 'ignore' || candidate === 'privacy') {
    return { page: 'capture', revealKey: 'clipboard.ignoreSecrets' };
  }
  if (candidate === 'storage') {
    return { page: 'storage', revealKey: 'storage.usage' };
  }
  if (candidate === 'permissions') {
    return { page: 'general', revealKey: 'system.accessibility' };
  }
  if (candidate === 'network' || candidate === 'proxy') {
    return { page: 'advanced', revealKey: 'system.proxyServer' };
  }
  if (candidate === 'backup' || candidate === 'dataDir') {
    return { page: 'storage', revealKey: 'storage.backup' };
  }
  if (candidate === 'system') return { page: 'advanced' };
  return pages.some(({ value }) => value === candidate)
    ? { page: candidate as SettingsPage }
    : { page: 'general' };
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

function isBlockingOverlayOpen(): boolean {
  return Boolean(
    document.querySelector('dialog[open]')
    || document.querySelector('.floating-panel')
    || document.querySelector('[data-recording]'),
  );
}

function isNonSearchEditableFocused(target: EventTarget | null, searchInput: HTMLInputElement | null): boolean {
  if (!(target instanceof HTMLElement) || target === searchInput) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
  if (target instanceof HTMLInputElement) {
    return target.type !== 'checkbox' && target.type !== 'radio' && target.type !== 'button' && target.type !== 'submit';
  }
  return false;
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

export function Settings(props: ViewProps) {
  return <SettingsToastProvider>
    <SettingsInner {...props} />
  </SettingsToastProvider>;
}

function SettingsInner({ t, snapshot, command, native, activity, suppressActivityBeam }: ViewProps) {
  const toast = useSettingsToast();
  const settingsCommand = useCallback(async (name: string, args?: Record<string, unknown>) => {
    try {
      await command(name, args);
    } catch {
      if (name === 'app_snapshot' && args?.silent) return;
      if (name === 'window_position_mode_set' || name === 'records_open_focus_set') {
        toast.error(t('clipboardSettingsSaveFailed'));
      } else if (name === 'permission_request' || name === 'translation_language_settings_open') {
        toast.error(t('nativeError'));
      } else {
        toast.error(t('settingsSaveFailed'));
      }
    }
  }, [command, t, toast]);
  const searchListId = useId();
  const shortcutWarningId = useId();
  const initialTarget = resolveSettingsTarget(snapshot.initialSettingsPage);
  const [page, setPage] = useState<SettingsPage>(() => initialTarget.page);
  const [shortcutRefRequest, setShortcutRefRequest] = useState<ShortcutReferenceRequest>(null);
  const shortcutRefNonce = useRef(0);

  const [appVersion, setAppVersion] = useState(FALLBACK_APP_VERSION);
  const [windowFocused, setWindowFocused] = useState(() => (typeof document === 'undefined' ? true : document.hasFocus()));
  const [compactSidebar, setCompactSidebar] = useState(() => (
    typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia('(max-width: 480px)').matches
      : false
  ));
  const [headerTitleVisible, setHeaderTitleVisible] = useState(false);
  const [openDropdown, setOpenDropdown] = useState<'language' | 'appearance' | null>(null);
  const [savingLaunch, setSavingLaunch] = useState(false);
  const [savingMenuBar, setSavingMenuBar] = useState(false);
  const [savingClearOnQuit, setSavingClearOnQuit] = useState(false);
  const [openingGithub, setOpeningGithub] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [activeResultIndex, setActiveResultIndex] = useState(0);
  const [samePageRevealNonce, setSamePageRevealNonce] = useState(0);
  const switchingPage = useRef(false);
  const lastSearchPointer = useRef<{ x: number; y: number } | null>(null);
  const permissionRefreshInFlight = useRef(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const contentRef = useRef<HTMLElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const searchResultsRef = useRef<HTMLDivElement>(null);
  const pendingHeadingFocus = useRef(false);
  const pendingSearchTarget = useRef<string | null>(initialTarget.revealKey ?? null);
  const pendingSamePageReveal = useRef<string | null>(null);
  const pendingRefGroup = useRef<ShortcutReferenceGroup | null>(null);
  const highlightTimer = useRef<number | null>(null);
  const highlightedNode = useRef<HTMLElement | null>(null);
  const storageTasksRef = useRef<StorageTaskStore | null>(null);
  if (!storageTasksRef.current) storageTasksRef.current = new StorageTaskStore();
  const storageTasks = storageTasksRef.current;
  const clipboardOptionsCacheRef = useRef<ClipboardOptionsCache>({});
  const pageRef = useRef(page);
  pageRef.current = page;
  const canManageRecords = native && !snapshot.storageError;
  const activeTheme = normalizeThemeId(snapshot.theme);
  const isMac = snapshot.capabilities.platform === 'macos';
  const hasShortcutErrors = snapshot.shortcutErrors.length > 0;
  const canAccessibility = snapshot.capabilities.accessibilityPermission;
  const canScreenRecording = snapshot.capabilities.screenRecordingPermission;
  const anyPermissionAvailable = canAccessibility || canScreenRecording;
  const hasUngrantedPermission = (canAccessibility && !snapshot.accessibility)
    || (canScreenRecording && !snapshot.screenRecording);
  const appleSelected = snapshot.translationPreferences.engine === 'apple';
  const appleAvailable = snapshot.capabilities.appleTranslation;
  const quickTranslateEnabled = snapshot.translationPreferences.quickTranslateEnabled ?? true;
  const autofillSelectedText = snapshot.translationPreferences.autofillSelectedText ?? true;
  const screenshotTranslateEnabled = snapshot.translationPreferences.screenshotTranslateEnabled ?? true;
  const showQuickTranslateAccessibilityBanner = quickTranslateEnabled
    && snapshot.capabilities.selection
    && autofillSelectedText
    && canAccessibility
    && !snapshot.accessibility;
  const showQuickTranslateScreenRecordingBanner = snapshot.capabilities.screenshotTranslation
    && screenshotTranslateEnabled
    && canScreenRecording
    && !snapshot.screenRecording;

  const groupedSearch = useMemo(() => {
    const isItemVisible = (item: SettingsSearchResult) => {
      if ((item.key === 'shortcuts.quickPaste' || item.key === 'shortcuts.quickPastePinned') && !isMac) return false;
      if (item.key === 'translation.appleLanguages' && !(appleSelected && appleAvailable)) return false;
      if (item.key === 'system.accessibility' && !canAccessibility) return false;
      if (item.key === 'system.screenRecording' && !canScreenRecording) return false;
      if (item.key === 'translation.accessibility' && !showQuickTranslateAccessibilityBanner) return false;
      if (item.key === 'translation.screenRecording' && !showQuickTranslateScreenRecordingBanner) return false;
      return true;
    };
    return searchSettingsGrouped(searchQuery, t)
      .map((group) => ({
        ...group,
        sections: group.sections
          .map((section) => ({
            ...section,
            items: section.items.filter(isItemVisible),
          }))
          .filter((section) => section.items.length > 0),
      }))
      .filter((group) => group.pageMatched || group.sections.length > 0);
  }, [
    searchQuery,
    t,
    isMac,
    appleSelected,
    appleAvailable,
    canAccessibility,
    canScreenRecording,
    showQuickTranslateAccessibilityBanner,
    showQuickTranslateScreenRecordingBanner,
  ]);
  const flatSearchItems = useMemo<FlatSearchItem[]>(() => {
    const items: FlatSearchItem[] = [];
    for (const group of groupedSearch) {
      items.push({ kind: 'page', key: group.key, page: group.page, title: group.pageTitle });
      for (const section of group.sections) {
        for (const item of section.items) {
          items.push({ kind: 'item', key: item.key, page: item.page, result: item });
        }
      }
    }
    return items;
  }, [groupedSearch]);

  const defaultSearchIndex = useMemo(() => {
    const first = groupedSearch[0];
    if (!first) return 0;
    return !first.pageMatched && first.sections.length > 0 ? 1 : 0;
  }, [groupedSearch]);

  const hasSearchQuery = searchQuery.trim().length > 0;
  const hasSearchResults = hasSearchQuery && flatSearchItems.length > 0;
  const clampedActiveResult = flatSearchItems.length > 0 ? Math.min(activeResultIndex, flatSearchItems.length - 1) : 0;

  useLayoutEffect(() => {
    if (!native) return;
    // Force initial style/layout resolution before signalling the native host to reveal the window.
    void document.documentElement.offsetHeight;
    let notified = false;
    let raf1 = 0;
    let raf2 = 0;
    const notifyReady = () => {
      if (notified) return;
      notified = true;
      void invoke('settings_ready').catch(() => {});
    };
    raf1 = window.requestAnimationFrame(() => {
      raf2 = window.requestAnimationFrame(notifyReady);
    });
    // Hidden macOS WKWebViews may suspend rAF before the window is ordered front.
    const timer = window.setTimeout(notifyReady, 32);
    return () => {
      notified = true;
      window.cancelAnimationFrame(raf1);
      window.cancelAnimationFrame(raf2);
      window.clearTimeout(timer);
    };
  }, [native]);

  useEffect(() => {
    if (!native) return;
    let active = true;
    void getVersion().then((value) => {
      if (active && value) setAppVersion(value);
    }).catch(() => {});
    return () => { active = false; };
  }, [native]);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(max-width: 480px)');
    const update = () => setCompactSidebar(mq.matches);
    update();
    mq.addEventListener?.('change', update);
    return () => mq.removeEventListener?.('change', update);
  }, []);

  useEffect(() => {
    if (!native || !anyPermissionAvailable || (page !== 'general' && page !== 'clipboard' && page !== 'translation')) return;
    const refreshPermissions = () => {
      if (document.hidden || permissionRefreshInFlight.current) return;
      permissionRefreshInFlight.current = true;
      void Promise.resolve(settingsCommand('app_snapshot', { silent: true })).finally(() => {
        permissionRefreshInFlight.current = false;
      });
    };
    const onVisibilityChange = () => {
      if (!document.hidden) refreshPermissions();
    };
    window.addEventListener('focus', refreshPermissions);
    document.addEventListener('visibilitychange', onVisibilityChange);
    const timer = hasUngrantedPermission
      ? window.setInterval(refreshPermissions, PERMISSION_POLL_INTERVAL_MS)
      : null;
    return () => {
      window.removeEventListener('focus', refreshPermissions);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      if (timer !== null) window.clearInterval(timer);
    };
  }, [native, anyPermissionAvailable, hasUngrantedPermission, page, settingsCommand]);

  useEffect(() => {
    const onFocus = () => setWindowFocused(true);
    const onBlur = () => setWindowFocused(false);
    window.addEventListener('focus', onFocus);
    window.addEventListener('blur', onBlur);
    return () => {
      window.removeEventListener('focus', onFocus);
      window.removeEventListener('blur', onBlur);
    };
  }, []);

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
      'input:not(:disabled), select:not(:disabled), textarea:not(:disabled), button:not(:disabled):not(.storage-usage-delete):not(.settings-shortcut-delete), [tabindex]:not([tabindex="-1"])',
    );
    if (control) {
      control.focus({ preventScroll: true });
    } else {
      const hadTabIndex = target.hasAttribute('tabindex');
      if (!hadTabIndex) target.setAttribute('tabindex', '-1');
      target.focus({ preventScroll: true });
      if (!hadTabIndex) {
        target.addEventListener('blur', () => { target.removeAttribute('tabindex'); }, { once: true });
      }
    }
    target.dataset.searchHighlight = 'true';
    highlightedNode.current = target;
    highlightTimer.current = window.setTimeout(clearSearchHighlight, SEARCH_HIGHLIGHT_MS);
  }

  useEffect(() => () => clearSearchHighlight(), []);

  useEffect(() => {
    setActiveResultIndex(defaultSearchIndex);
  }, [searchQuery, defaultSearchIndex]);

  useEffect(() => {
    if (!hasSearchResults) return;
    searchResultsRef.current
      ?.querySelector<HTMLElement>('[aria-selected="true"]')
      ?.scrollIntoView({ block: 'nearest' });
  }, [clampedActiveResult, hasSearchResults]);

  function selectTheme(next: ThemeId) {
    if (next === activeTheme) return;
    void settingsCommand('theme_set', { theme: next });
  }

  useEffect(() => registerSettingsFlush((reason) => {
    if (reason === 'close' && storageTasks.hasBlockingCloseTask(pageRef.current === 'storage')) {
      return 'blocked';
    }
    return 'ok';
  }), [storageTasks]);

  function switchPage(
    next: SettingsPage,
    focusHeading = false,
    searchTargetKey: string | null = null,
    fromSearch = false,
    targetRefGroup: ShortcutReferenceGroup | null = null,
  ) {
    const applySubTargets = () => {
      if (next === 'shortcuts' && targetRefGroup) {
        shortcutRefNonce.current += 1;
        setShortcutRefRequest({ group: targetRefGroup, nonce: shortcutRefNonce.current });
      }
    };

    const commitSamePage = () => {
      applySubTargets();
      if (searchTargetKey) {
        if (targetRefGroup) {
          pendingSamePageReveal.current = searchTargetKey;
          setSamePageRevealNonce((n) => n + 1);
        } else {
          revealSettingKey(searchTargetKey);
        }
      } else if (fromSearch) {
        if (contentRef.current) contentRef.current.scrollTop = 0;
        headingRef.current?.focus({ preventScroll: true });
      }
    };

    const runGuardedNavigation = (commit: () => void, onBlockedOrCancelled?: () => void) => {
      const result = flushSettingsBeforeClose('navigate');
      if (result === 'ok') { commit(); return; }
      if (result === 'blocked') {
        onBlockedOrCancelled?.();
        return;
      }
      switchingPage.current = true;
      void result.then((outcome) => {
        if (outcome === 'ok') commit();
        else onBlockedOrCancelled?.();
      }).finally(() => {
        switchingPage.current = false;
      });
    };

    if (next === pageRef.current) {
      if (switchingPage.current) return;
      commitSamePage();
      return;
    }
    if (switchingPage.current) return;
    const clearPendingTarget = () => {
      pendingHeadingFocus.current = false;
      pendingSearchTarget.current = null;
      pendingRefGroup.current = null;
    };
    pendingHeadingFocus.current = searchTargetKey ? false : focusHeading;
    pendingSearchTarget.current = searchTargetKey;
    pendingRefGroup.current = targetRefGroup;
    const commitNavigation = () => {
      if (next === 'shortcuts' && pendingRefGroup.current) {
        shortcutRefNonce.current += 1;
        setShortcutRefRequest({ group: pendingRefGroup.current, nonce: shortcutRefNonce.current });
      }
      pendingRefGroup.current = null;
      setPage(next);
    };
    runGuardedNavigation(commitNavigation, clearPendingTarget);
  }

  function selectFlatSearchItem(entry: FlatSearchItem) {
    if (entry.kind === 'page') {
      switchPage(entry.page, true, null, true);
    } else {
      switchPage(
        entry.page,
        false,
        entry.result.key,
        true,
        entry.result.disclosureGroup ?? null,
      );
    }
  }

  const switchPageRef = useRef(switchPage);
  switchPageRef.current = switchPage;
  const searchQueryRef = useRef(searchQuery);
  searchQueryRef.current = searchQuery;

  function requestWindowClose() {
    if (!native) return;
    void getCurrentWindow().close().catch(() => {});
  }

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      const primary = isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;

      // Cmd/Ctrl+F focuses and selects sidebar search.
      if (primary && !event.altKey && !event.shiftKey && (event.code === 'KeyF' || event.key.toLowerCase() === 'f')) {
        if (document.querySelector('dialog[open]') || document.querySelector('[data-recording]')) return;
        event.preventDefault();
        searchInputRef.current?.focus({ preventScroll: true });
        searchInputRef.current?.select();
        return;
      }

      // Escape: clear search query if present, otherwise close settings window when no overlay/editor is active.
      if (event.key === 'Escape' && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
        if (isBlockingOverlayOpen()) return;
        if (searchQueryRef.current.length > 0) {
          event.preventDefault();
          setSearchQuery('');
          return;
        }
        if (isNonSearchEditableFocused(event.target, searchInputRef.current)) return;
        event.preventDefault();
        requestWindowClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [isMac, native]);

  useLayoutEffect(() => {
    toast.clear();
    setHeaderTitleVisible(false);
    if (contentRef.current) contentRef.current.scrollTop = 0;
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
  }, [page, toast]);

  useLayoutEffect(() => {
    const key = pendingSamePageReveal.current;
    if (!key) return;
    pendingSamePageReveal.current = null;
    revealSettingKey(key);
  }, [samePageRevealNonce]);

  useEffect(() => {
    setOpenDropdown(null);
  }, [page, snapshot.locale]);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    let removeClose: (() => void) | undefined;
    void listen<string>('settings_page_requested', ({ payload }) => {
      if (disposed) return;
      const target = resolveSettingsTarget(payload);
      switchPageRef.current(target.page, false, target.revealKey ?? null, false);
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
    try { await invoke('launch_at_login_set', { enabled }); }
    catch { toast.error(t('launchAtLoginFailed')); }
    finally { setSavingLaunch(false); }
  }

  async function saveShowInMenuBar(visible: boolean) {
    if (!native || !snapshot.capabilities.menuBarToggle || snapshot.storageError || savingMenuBar) return;
    setSavingMenuBar(true);
    try { await invoke('show_in_menu_bar_set', { visible }); }
    catch { toast.error(t('showInMenuBarFailed')); }
    finally { setSavingMenuBar(false); }
  }

  async function saveClearOnQuit(enabled: boolean) {
    if (!canManageRecords || savingClearOnQuit) return;
    setSavingClearOnQuit(true);
    try { await invoke('clipboard_behavior_set', { clearOnQuit: enabled }); }
    catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { setSavingClearOnQuit(false); }
  }

  async function openGithub() {
    if (openingGithub) return;
    if (!native) {
      window.open(PROJECT_GITHUB_URL, '_blank', 'noopener,noreferrer');
      return;
    }
    if (!snapshot.capabilities.clipboardOpenTarget) return;
    setOpeningGithub(true);
    try { await invoke('settings_open_github'); }
    catch { toast.error(t('settingsOpenGithubFailed')); }
    finally { setOpeningGithub(false); }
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
      aria-describedby="show-in-menu-bar-subtitle"
      checked={snapshot.showInMenuBar}
      aria-disabled={savingMenuBar || undefined}
      onChange={(event) => void saveShowInMenuBar(event.target.checked)}
    />;
  }

  const searchShortcut = isMac ? '⌘F' : 'Ctrl+F';
  const settingsShortcut = isMac ? '⌘,' : 'Ctrl+,';
  const searchLabel = t('settingsSearchShortcutHint').replace('{shortcut}', searchShortcut);
  const pageTitle = t(settingsPageTitleKey(page));
  const shortcutWarningText = t(snapshot.showInMenuBar ? 'shortcutFailed' : 'shortcutFailedNoMenuBar');

  let runningIndex = 0;

  const handleSearchPointerMove = (event: React.PointerEvent<HTMLButtonElement>, index: number) => {
    const prev = lastSearchPointer.current;
    if (prev && prev.x === event.clientX && prev.y === event.clientY) return;
    lastSearchPointer.current = { x: event.clientX, y: event.clientY };
    setActiveResultIndex(index);
  };

  const renderSidebarBody = () => {
    if (!hasSearchQuery || compactSidebar) {
      return <nav aria-label={t('settings')}>
        {pageGroups.map((group, groupIndex) => (
          <div key={group[0].value} className="settings-nav-group">
            {groupIndex > 0 && <div className="settings-nav-divider" role="separator" />}
            {group.map(({ value, icon: Icon }) => {
              const label = t(settingsPageTitleKey(value));
              const showWarning = value === 'shortcuts' && hasShortcutErrors;
              return <button
                type="button"
                key={value}
                aria-label={label}
                aria-current={page === value ? 'page' : undefined}
                aria-describedby={showWarning ? shortcutWarningId : undefined}
                onClick={() => void switchPage(value, true)}
              >
                <span className="settings-nav-icon" aria-hidden="true"><Icon /></span>
                <span className="settings-nav-label">{label}</span>
                {showWarning && <>
                  <span id={shortcutWarningId} className="sr-only">{shortcutWarningText}</span>
                  <span className="settings-nav-warning" title={shortcutWarningText} aria-hidden="true">
                    <AlertTriangle aria-hidden="true" />
                  </span>
                </>}
              </button>;
            })}
          </div>
        ))}
      </nav>;
    }
    if (!hasSearchResults) {
      return <p className="settings-search-empty" role="status">{t('settingsSearchEmpty')}</p>;
    }
    return <div ref={searchResultsRef} id={searchListId} className="settings-search-results" role="listbox" aria-label={t('settingsSearchResults')}>
      {groupedSearch.map((group) => {
        const pageIdx = runningIndex++;
        const PageIcon = PAGE_ICON_MAP[group.page];
        return <div key={group.key} className="settings-search-group" role="group" aria-label={group.pageTitle}>
          <button
            id={`${searchListId}-${pageIdx}`}
            type="button"
            role="option"
            tabIndex={-1}
            className="settings-search-result settings-search-result-page"
            aria-selected={pageIdx === clampedActiveResult}
            onPointerMove={(event) => handleSearchPointerMove(event, pageIdx)}
            onClick={() => selectFlatSearchItem(flatSearchItems[pageIdx])}
          >
            <span className="settings-search-result-icon" aria-hidden="true"><PageIcon /></span>
            <span className="settings-search-result-title">{group.pageTitle}</span>
          </button>
          {group.sections.map((section) => (
            <div key={`${group.key}.${section.sectionTitle}`} className="settings-search-section" role="group" aria-label={section.sectionTitle}>
              <div className="settings-search-section-title" aria-hidden="true">{section.sectionTitle}</div>
              {section.items.map((item) => {
                const itemIdx = runningIndex++;
                return <button
                  key={item.key}
                  id={`${searchListId}-${itemIdx}`}
                  type="button"
                  role="option"
                  tabIndex={-1}
                  className="settings-search-result settings-search-result-item"
                  aria-selected={itemIdx === clampedActiveResult}
                  onPointerMove={(event) => handleSearchPointerMove(event, itemIdx)}
                  onClick={() => selectFlatSearchItem(flatSearchItems[itemIdx])}
                >
                  <span className="settings-search-result-text">
                    <span className="settings-search-result-title">{item.title}</span>
                    {item.matchHint && <span className="settings-search-result-hint">{item.matchHint}</span>}
                  </span>
                </button>;
              })}
            </div>
          ))}
        </div>;
      })}
    </div>;
  };

  const showInMenuBarInteractive = native && snapshot.capabilities.menuBarToggle && !snapshot.storageError;

  return <SettingsModalBeamContext.Provider value={suppressActivityBeam}><StorageTaskContext.Provider value={storageTasks}><ClipboardOptionsCacheContext.Provider value={clipboardOptionsCacheRef.current}><div className="settings-shell" data-window-focused={windowFocused ? 'true' : 'false'} data-header-visible={headerTitleVisible ? 'true' : 'false'}>
    <aside className="settings-sidebar">
      <div className="settings-sidebar-drag" data-tauri-drag-region aria-hidden="true" />
      <div className="settings-sidebar-body">
        <div className="settings-search-box">
          <Search className="settings-search-icon" aria-hidden="true" />
          <input
            ref={searchInputRef}
            type="search"
            role="combobox"
            className="settings-search-input"
            value={searchQuery}
            placeholder={t('settingsSearchPlaceholder')}
            aria-label={searchLabel}
            aria-autocomplete="list"
            aria-expanded={hasSearchResults}
            aria-controls={hasSearchResults ? searchListId : undefined}
            aria-activedescendant={hasSearchResults ? `${searchListId}-${clampedActiveResult}` : undefined}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => setSearchQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.keyCode === 229) return;
              if (event.key === 'Escape') {
                event.preventDefault();
                event.stopPropagation();
                if (searchQuery) {
                  setSearchQuery('');
                } else if (!isBlockingOverlayOpen()) {
                  requestWindowClose();
                }
                return;
              }
              if (flatSearchItems.length === 0) return;
              if (event.key === 'ArrowDown') {
                event.preventDefault();
                setActiveResultIndex((prev) => (prev + 1) % flatSearchItems.length);
              } else if (event.key === 'ArrowUp') {
                event.preventDefault();
                setActiveResultIndex((prev) => (prev - 1 + flatSearchItems.length) % flatSearchItems.length);
              } else if (event.key === 'Home') {
                event.preventDefault();
                setActiveResultIndex(0);
              } else if (event.key === 'End') {
                event.preventDefault();
                setActiveResultIndex(flatSearchItems.length - 1);
              } else if (event.key === 'Enter') {
                event.preventDefault();
                selectFlatSearchItem(flatSearchItems[clampedActiveResult] ?? flatSearchItems[0]);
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

        {renderSidebarBody()}

        <footer
          className="settings-sidebar-footer"
          title={t('settingsAboutHeading')}
          onClick={() => switchPage('about', false, null, false)}
        >
          Nami {appVersion}
        </footer>
      </div>
    </aside>
    <div className="settings-content-pane">
      <header className="settings-header">
        <div className="settings-content-drag" data-tauri-drag-region aria-hidden="true" />
        <span
          className="settings-header-title"
          data-visible="true"
          data-scrolled={headerTitleVisible ? 'true' : 'false'}
          aria-hidden="true"
        >
          {pageTitle}
        </span>
      </header>
      <section
        key={page}
        ref={contentRef}
        className="settings-content"
        aria-labelledby="settings-page-title"
        onScroll={(event) => {
          const nextVisible = event.currentTarget.scrollTop > HEADER_TITLE_SCROLL_THRESHOLD;
          setHeaderTitleVisible((prev) => (prev === nextVisible ? prev : nextVisible));
        }}
      >
        <div className="settings-page">
          <h1 id="settings-page-title" ref={headingRef} tabIndex={-1} className="sr-only">{pageTitle}</h1>

          {page === 'general' && <div className="settings-sections">
            <section aria-labelledby="settings-app-heading">
              <div className="settings-section-heading">
                <h2 id="settings-app-heading">{t('settingsAppHeading')}</h2>
              </div>
              <div className="settings-group">
                <div className="settings-search-row" data-setting-key="general.locale">
                  <SettingsField htmlFor={native && snapshot.storageError ? undefined : 'interface-language'} label={t('interfaceLanguage')}>
                    {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                      <SearchableDropdown id="interface-language" value={snapshot.locale} onChange={(locale) => void settingsCommand('locale_set', { locale: locale as Locale })}
                        label={t('interfaceLanguage')} items={[{ code: 'en', name: 'English' }, { code: 'zh-CN', name: '简体中文' }]}
                        open={openDropdown === 'language'} onOpenChange={(open) => setOpenDropdown(open ? 'language' : null)} t={t} side="bottom" searchable={false} settings />}
                  </SettingsField>
                </div>
                <div className="settings-search-row" data-setting-key="general.launchAtLogin">
                  <SettingsField
                    htmlFor={native && snapshot.capabilities.launchAtLogin ? 'launch-at-login' : undefined}
                    label={t('launchAtLogin')}
                  >
                    {native && snapshot.capabilities.launchAtLogin
                      ? <input id="launch-at-login" type="checkbox" className="settings-checkbox" checked={snapshot.launchAtLogin} aria-disabled={savingLaunch || undefined} onChange={(event) => void saveLaunchAtLogin(event.target.checked)} />
                      : <span className="settings-badge">{t('platformUnavailable')}</span>}
                  </SettingsField>
                </div>
                <div className="settings-search-row" data-setting-key="general.showInMenuBar">
                  <SettingsField
                    htmlFor={showInMenuBarInteractive ? 'show-in-menu-bar' : undefined}
                    label={t('showInMenuBar')}
                    subtitle={t('showInMenuBarSubtitle').replace('{shortcut}', settingsShortcut)}
                    subtitleId={showInMenuBarInteractive ? 'show-in-menu-bar-subtitle' : undefined}
                  >
                    {renderShowInMenuBarControl()}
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
                  <SettingsField label={t('theme')} labelId="interface-theme-label">
                    {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                      <div className="settings-theme-controls">
                        <div className="settings-theme-picker">
                          <ThemeSwatches activeTheme={activeTheme} locale={snapshot.locale} label={t('themePalette')} onSelect={selectTheme} />
                          <span className="settings-theme-name">{themeDisplayName(THEME_PRESETS.find((preset) => preset.id === activeTheme) ?? THEME_PRESETS[0], snapshot.locale)}</span>
                        </div>
                        <span className="settings-theme-divider" aria-hidden="true" />
                        <SearchableDropdown id="interface-appearance" value={snapshot.appearance ?? 'system'}
                          onChange={(mode) => void settingsCommand('appearance_set', { mode: mode as AppearanceMode })}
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

            <SystemPermissionsSection t={t} snapshot={snapshot} command={settingsCommand} native={native} />
          </div>}

          {page === 'clipboard' && <ClipboardSettings t={t} snapshot={snapshot} command={settingsCommand} native={native} activity={activity} />}

          {page === 'capture' && <div className="settings-sections clipboard-settings">
            <ClipboardCapturePrivacySections t={t} snapshot={snapshot} native={native} activity={activity} />
          </div>}

          {page === 'storage' && <div className="settings-sections clipboard-settings">
            <HistoryStorageSettings
              t={t}
              available={canManageRecords}
              storageUnavailable={Boolean(snapshot.storageError)}
              clearOnQuit={Boolean(snapshot.clipboardControls?.clearOnQuit)}
              savingClearOnQuit={savingClearOnQuit}
              onSaveClearOnQuit={(enabled) => void saveClearOnQuit(enabled)}
              locale={resolveLanguage(snapshot.locale)}
              activity={activity}
            />

            <BackupSettings
              t={t}
              locale={resolveLanguage(snapshot.locale)}
              available={native && !snapshot.storageError && snapshot.capabilities.localBackup}
              storageUnavailable={Boolean(snapshot.storageError)}
              locationsAvailable={native && snapshot.capabilities.storageLocations}
              locationsWritable={native && !snapshot.storageError && snapshot.capabilities.storageLocations}
              activity={activity}
            />
          </div>}

          {page === 'translation' && <TranslationSettings t={t} snapshot={snapshot} command={settingsCommand} native={native} />}
          {page === 'shortcuts' && <HotKeySettings t={t} snapshot={snapshot} native={native} expandedReferenceRequest={shortcutRefRequest} />}

          {page === 'advanced' && <div className="settings-sections">
            <ProxySettingsSection
              t={t}
              preferences={snapshot.translationPreferences}
              native={native}
              command={command}
              storageUnavailable={native && Boolean(snapshot.storageError)}
            />

            <LogFolderSettings t={t} locationsAvailable={native && snapshot.capabilities.storageLocations} />
          </div>}

          {page === 'about' && <div className="settings-sections">
            <section aria-labelledby="settings-about-heading">
              <div className="settings-section-heading">
                <h2 id="settings-about-heading">{t('settingsAboutNamiHeading')}</h2>
              </div>
              <div className="settings-group">
                <div className="settings-search-row" data-setting-key="general.version">
                  <SettingsField label={t('settingsVersionLabel')}>
                    <span className="settings-badge">{`Nami ${appVersion}`}</span>
                  </SettingsField>
                </div>
                <div className="settings-search-row" data-setting-key="general.github">
                  <SettingsField
                    label={t('settingsGithub')}
                    subtitle={PROJECT_GITHUB_URL}
                  >
                    <button
                      type="button"
                      className="settings-action"
                      disabled={native && !snapshot.capabilities.clipboardOpenTarget}
                      aria-disabled={openingGithub || undefined}
                      onClick={() => void openGithub()}
                    >
                      {t('settingsOpenAction')}
                    </button>
                  </SettingsField>
                </div>
              </div>
            </section>
          </div>}
        </div>
      </section>
    </div>
    <SettingsToastHost />
  </div></ClipboardOptionsCacheContext.Provider></StorageTaskContext.Provider></SettingsModalBeamContext.Provider>;
}
