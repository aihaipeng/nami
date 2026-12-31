import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  AlertTriangle,
  Ban,
  Check,
  ClipboardList,
  Download,
  Info,
  Languages,
  Palette,
  RefreshCw,
  Settings as SettingsIcon,
} from 'lucide-react';
import type { ViewProps } from '../App';
import type { AppUpdateCheckResult, Locale } from '../shared/contracts';
import { ActionTooltipHost } from '../shared/ActionTooltip';
import { resolveLanguage, type MessageKey } from '../shared/i18n';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { suppressHover } from '../shared/windowMoveGuard';
import './settings.css';
import { AboutBrandLogo } from './AboutBrandLogo';
import { AppearanceSettings } from './AppearanceSettings';
import { ClipboardOptionsCacheContext, type ClipboardOptionsCache } from './ClipboardOptions';
import { ClipboardTabSettings } from './ClipboardSettings';
import { GlobalShortcutsSection, shortcutFailureMessageKey } from './HotKeySettings';
import { HistoryStorageSettings } from './HistoryStorageSettings';
import { IgnoreTabSettings, type IgnoreSubTab } from './IgnoreSettings';
import { OnboardingView } from './OnboardingView';
import { SettingsModalBeamContext } from './SettingsDialog';
import { SettingsField } from './SettingsField';
import { SettingsOverlayScrollbar } from './SettingsOverlayScrollbar';
import { SettingsToastHost, SettingsToastProvider, useSettingsToast } from './SettingsToast';
import { SystemPermissionsSection } from './SystemPermissionsSection';
import { TranslationSettings } from './TranslationSettings';
import {
  flushSettingsBeforeClose,
  registerSettingsFlush,
} from './autoSave';
import { StorageTaskContext, StorageTaskStore } from './storageTaskState';

const FALLBACK_APP_VERSION = '1.0.0';
const PROJECT_WEBSITE_URL = 'https://namipaste.com';
const PROJECT_GITHUB_URL = 'https://github.com/atheboron/nami';
const PROJECT_SUPPORT_EMAIL = 'support@namipaste.com';
const PROJECT_RELEASES_URL = 'https://github.com/atheboron/nami/releases/latest';
const PERMISSION_POLL_INTERVAL_MS = 2000;
const UPDATE_FEEDBACK_RESET_MS = 2400;

function StorageHardDriveIcon({ 'aria-hidden': ariaHidden = true }: { 'aria-hidden'?: boolean }) {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" aria-hidden={ariaHidden}>
    <path d="M2.15 14.9 5.5 6.2A2.2 2.2 0 0 1 7.55 5h8.9a2.2 2.2 0 0 1 2.05 1.2l3.35 8.7" />
    <rect x="2" y="12" width="20" height="8" rx="4" />
    <circle cx="17.2" cy="16" r="1.2" fill="currentColor" stroke="none" />
  </svg>;
}

export type SettingsPage =
  | 'general'
  | 'appearance'
  | 'clipboard'
  | 'ignore'
  | 'translation'
  | 'data'
  | 'about';

export const SETTINGS_PAGE_HEIGHTS: Record<SettingsPage, number> = {
  general: 510,
  appearance: 741,
  clipboard: 729,
  ignore: 504,
  translation: 513,
  data: 460,
  about: 360,
};

// Mirrors Rust `windows_common::settings_initial_height_for_page` on Windows:
// deducts the 38px virtual titlebar (Windows uses the native OS caption bar),
// omits macOS-only System Permissions on General, omits Recent Copy on Appearance (-36px),
// and keeps short tabs aligned with their compact Windows heights.
export const WINDOWS_SETTINGS_PAGE_HEIGHTS: Record<SettingsPage, number> = {
  general: 460,
  appearance: 667,
  clipboard: 691,
  ignore: 466,
  translation: 475,
  data: 460,
  about: 322,
};

function settingsHeightForPage(page: SettingsPage, platform: string, onboarding = false): number {
  if (onboarding) return platform === 'windows' ? 480 : 560;
  return platform === 'windows' ? WINDOWS_SETTINGS_PAGE_HEIGHTS[page] : SETTINGS_PAGE_HEIGHTS[page];
}

const TABS: readonly { value: SettingsPage; titleKey: MessageKey; icon: typeof SettingsIcon }[] = [
  { value: 'general', titleKey: 'general', icon: SettingsIcon },
  { value: 'appearance', titleKey: 'appearancePage', icon: Palette },
  { value: 'clipboard', titleKey: 'clipboard', icon: ClipboardList },
  { value: 'ignore', titleKey: 'ignorePage', icon: Ban },
  { value: 'translation', titleKey: 'translationPage', icon: Languages },
  { value: 'data', titleKey: 'dataPage', icon: StorageHardDriveIcon as typeof SettingsIcon },
  { value: 'about', titleKey: 'settingsAboutHeading', icon: Info },
];

function settingsPageTitleKey(page: SettingsPage): MessageKey {
  return TABS.find((tab) => tab.value === page)?.titleKey ?? 'general';
}

type ResolvedSettingsTarget = {
  page: SettingsPage;
  revealKey?: string | null;
  ignoreSubTab?: IgnoreSubTab;
};

function resolveSettingsTarget(candidate?: string): ResolvedSettingsTarget {
  if (!candidate) return { page: 'general' };
  if (candidate === 'translationPage') return { page: 'translation' };
  if (candidate === 'hotkey' || candidate === 'hotKey' || candidate === 'shortcuts') {
    return { page: 'general', revealKey: 'shortcuts.globalClipboard' };
  }
  if (candidate === 'capture') {
    return { page: 'clipboard', revealKey: 'clipboard.recordingTypes' };
  }
  if (candidate === 'interaction') {
    return { page: 'clipboard' };
  }
  if (candidate === 'ignore' || candidate === 'privacy') {
    return { page: 'ignore', ignoreSubTab: 'apps' };
  }
  if (candidate === 'ignoredTypes') {
    return { page: 'ignore', ignoreSubTab: 'types' };
  }
  if (candidate === 'ignoredRegex') {
    return { page: 'ignore', ignoreSubTab: 'regex' };
  }
  if (candidate === 'storage') {
    return { page: 'data', revealKey: 'storage.usage' };
  }
  if (candidate === 'permissions') {
    return { page: 'general', revealKey: 'system.accessibility' };
  }
  if (candidate === 'advanced' || candidate === 'system') {
    return { page: 'general' };
  }
  if (candidate === 'smartViews') {
    return { page: 'appearance', revealKey: 'smartViews' };
  }
  return TABS.some(({ value }) => value === candidate)
    ? { page: candidate as SettingsPage }
    : { page: 'general' };
}

function isBlockingOverlayOpen(): boolean {
  return Boolean(
    document.querySelector('dialog[open]')
    || document.querySelector('.floating-panel')
    || document.querySelector('.settings-help-tooltip[data-visible="true"]')
    || document.querySelector('[data-recording]'),
  );
}

function isEditableFocused(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
  if (target instanceof HTMLInputElement) {
    return target.type !== 'checkbox' && target.type !== 'radio' && target.type !== 'range' && target.type !== 'button' && target.type !== 'submit';
  }
  return false;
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

  const shortcutWarningId = useId();
  const contentId = useId();
  const initialTarget = resolveSettingsTarget(snapshot.initialSettingsPage);
  const [page, setPage] = useState<SettingsPage>(() => initialTarget.page);
  const [ignoreSubTab, setIgnoreSubTab] = useState<IgnoreSubTab>(() => initialTarget.ignoreSubTab ?? 'apps');
  const [appVersion, setAppVersion] = useState(FALLBACK_APP_VERSION);
  const [windowFocused, setWindowFocused] = useState(() => (typeof document === 'undefined' ? true : document.hasFocus()));
  const [openLanguage, setOpenLanguage] = useState(false);
  const [savingLaunch, setSavingLaunch] = useState(false);
  const [openingGithub, setOpeningGithub] = useState(false);
  const [openingEmail, setOpeningEmail] = useState(false);
  const [openingLink, setOpeningLink] = useState<string | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateInstallFailed, setUpdateInstallFailed] = useState(false);
  const [updateResult, setUpdateResult] = useState<AppUpdateCheckResult | null>(null);
  const [updateCheckFailed, setUpdateCheckFailed] = useState(false);
  const updateResetTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [onboardingDismissed, setOnboardingDismissed] = useState(() => Boolean(snapshot.initialSettingsPage));
  const [storageRefreshSignal, setStorageRefreshSignal] = useState(0);
  const isOnboarding = snapshot.onboardingCompleted === false && !snapshot.storageError && !onboardingDismissed;
  const isOnboardingRef = useRef(isOnboarding);
  isOnboardingRef.current = isOnboarding;

  const switchingPage = useRef(false);
  const permissionRefreshInFlight = useRef(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const contentRef = useRef<HTMLElement>(null);
  const pageContentRef = useRef<HTMLDivElement>(null);
  const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const pendingHeadingFocus = useRef(false);
  const pendingRevealKey = useRef<string | null>(initialTarget.revealKey ?? null);
  const readySentRef = useRef(false);
  const lastReportedHeightRef = useRef<number | null>(null);
  const hasSwitchedPageRef = useRef(false);
  const resizeLockTimerRef = useRef<number | null>(null);
  const initialPageRef = useRef(page);
  if (page !== initialPageRef.current) {
    hasSwitchedPageRef.current = true;
  }
  const storageTasksRef = useRef<StorageTaskStore | null>(null);
  if (!storageTasksRef.current) storageTasksRef.current = new StorageTaskStore();
  const storageTasks = storageTasksRef.current;
  const clipboardOptionsCacheRef = useRef<ClipboardOptionsCache>({});
  const pageRef = useRef(page);
  pageRef.current = page;
  const platformRef = useRef(snapshot.capabilities.platform);
  platformRef.current = snapshot.capabilities.platform;

  const canManageRecords = native && !snapshot.storageError;
  const hasShortcutErrors = snapshot.shortcutErrors.length > 0;
  const canAccessibility = snapshot.capabilities.accessibilityPermission;
  const canScreenRecording = snapshot.capabilities.screenRecordingPermission;
  const canFullDiskAccess = snapshot.capabilities.fullDiskAccessPermission;
  const anyPermissionAvailable = canAccessibility || canScreenRecording || canFullDiskAccess;
  const needsAccessibility = canAccessibility && !snapshot.accessibility;
  const needsScreenRecording = canScreenRecording && !snapshot.screenRecording;
  const needsFullDiskAccess = canFullDiskAccess && !snapshot.fullDiskAccess;
  const hasUngrantedPermission = isOnboarding
    ? needsAccessibility
    : page === 'general'
      ? needsAccessibility || needsScreenRecording || needsFullDiskAccess
      : page === 'translation'
        ? needsAccessibility || needsScreenRecording
        : page === 'clipboard' && needsAccessibility;

  useLayoutEffect(() => {
    if (!native) return;
    void document.documentElement.offsetHeight;
    let notified = false;
    let raf1 = 0;
    let raf2 = 0;
    const notifyReady = () => {
      if (notified) return;
      notified = true;
      const height = settingsHeightForPage(pageRef.current, platformRef.current, isOnboardingRef.current);
      readySentRef.current = true;
      lastReportedHeightRef.current = height;
      void invoke('settings_ready', { height }).catch(() => {});
    };
    raf1 = window.requestAnimationFrame(() => {
      raf2 = window.requestAnimationFrame(notifyReady);
    });
    const timer = window.setTimeout(notifyReady, 32);
    return () => {
      notified = true;
      readySentRef.current = false;
      lastReportedHeightRef.current = null;
      window.cancelAnimationFrame(raf1);
      window.cancelAnimationFrame(raf2);
      window.clearTimeout(timer);
    };
  }, [native]);

  useLayoutEffect(() => {
    if (!native || !readySentRef.current) return;
    const nextHeight = settingsHeightForPage(page, snapshot.capabilities.platform, isOnboarding);
    if (lastReportedHeightRef.current === nextHeight) return;
    lastReportedHeightRef.current = nextHeight;
    contentRef.current?.setAttribute('data-resizing', 'true');
    if (resizeLockTimerRef.current !== null) window.clearTimeout(resizeLockTimerRef.current);
    resizeLockTimerRef.current = window.setTimeout(() => {
      resizeLockTimerRef.current = null;
      contentRef.current?.removeAttribute('data-resizing');
    }, 260);
    void invoke('settings_resize_height', { height: nextHeight }).catch(() => {});
    return () => {
      if (resizeLockTimerRef.current !== null) {
        window.clearTimeout(resizeLockTimerRef.current);
        resizeLockTimerRef.current = null;
      }
      contentRef.current?.removeAttribute('data-resizing');
    };
  }, [native, page, snapshot.capabilities.platform, isOnboarding]);

  useEffect(() => {
    if (!native) return;
    let active = true;
    void getVersion().then((value) => {
      if (active && value) setAppVersion(value);
    }).catch(() => {});
    return () => { active = false; };
  }, [native]);

  useEffect(() => {
    if (!native || !anyPermissionAvailable || (!isOnboarding && page !== 'general' && page !== 'clipboard' && page !== 'translation')) return;
    const refreshPermissions = () => {
      if (document.hidden || permissionRefreshInFlight.current) return;
      permissionRefreshInFlight.current = true;
      void Promise.resolve(settingsCommand('app_snapshot', { silent: true, permissionsOnly: true })).finally(() => {
        permissionRefreshInFlight.current = false;
      });
    };
    const onVisibilityChange = () => {
      if (!document.hidden) refreshPermissions();
    };
    window.addEventListener('focus', refreshPermissions);
    document.addEventListener('visibilitychange', onVisibilityChange);
    const timer = hasUngrantedPermission && windowFocused
      ? window.setInterval(refreshPermissions, PERMISSION_POLL_INTERVAL_MS)
      : null;
    return () => {
      window.removeEventListener('focus', refreshPermissions);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      if (timer !== null) window.clearInterval(timer);
    };
  }, [native, anyPermissionAvailable, hasUngrantedPermission, windowFocused, page, isOnboarding, settingsCommand]);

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

  function revealSettingKey(key: string) {
    const target = Array.from(document.querySelectorAll<HTMLElement>('[data-setting-key]'))
      .find((node) => node.dataset.settingKey === key);
    if (!target) return;
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    target.scrollIntoView({ block: 'center', behavior: reduced ? 'auto' : 'smooth' });
  }

  useEffect(() => registerSettingsFlush((reason) => {
    if (reason === 'close' && storageTasks.hasBlockingCloseTask(pageRef.current === 'data')) {
      return 'blocked';
    }
    return 'ok';
  }), [storageTasks]);

  function switchPage(
    next: SettingsPage,
    focusHeading = false,
    revealKey: string | null = null,
  ) {
    const commitSamePage = () => {
      if (revealKey) revealSettingKey(revealKey);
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
      pendingRevealKey.current = null;
    };
    pendingHeadingFocus.current = revealKey ? false : focusHeading;
    pendingRevealKey.current = revealKey;
    runGuardedNavigation(() => {
      suppressHover();
      setPage(next);
    }, clearPendingTarget);
  }

  const switchPageRef = useRef(switchPage);
  switchPageRef.current = switchPage;

  function requestWindowClose() {
    if (!native) return;
    void getCurrentWindow().close().catch(() => {});
  }

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
      if (
        snapshot.capabilities.platform !== 'macos'
        && !event.repeat
        && event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey
        && (event.code === 'KeyW' || event.key.toLowerCase() === 'w')
        && !document.querySelector('[data-recording]')
      ) {
        event.preventDefault();
        requestWindowClose();
        return;
      }
      if (event.key === 'Escape' && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey) {
        if (isBlockingOverlayOpen() || isEditableFocused(event.target)) return;
        event.preventDefault();
        requestWindowClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [native, snapshot.capabilities.platform]);

  useLayoutEffect(() => {
    if (isOnboarding) return;
    toast.clear();
    if (contentRef.current) contentRef.current.scrollTop = 0;
    const targetKey = pendingRevealKey.current;
    if (targetKey) {
      pendingRevealKey.current = null;
      pendingHeadingFocus.current = false;
      revealSettingKey(targetKey);
      return;
    }
    if (!pendingHeadingFocus.current) return;
    pendingHeadingFocus.current = false;
    headingRef.current?.focus({ preventScroll: true });
  }, [isOnboarding, page, toast]);

  useEffect(() => {
    setOpenLanguage(false);
  }, [page, snapshot.locale]);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    let removeClose: (() => void) | undefined;
    void listen<string>('settings_page_requested', ({ payload }) => {
      if (disposed) return;
      const target = resolveSettingsTarget(payload);
      if (target.ignoreSubTab) setIgnoreSubTab(target.ignoreSubTab);
      if (target.page === 'data') setStorageRefreshSignal((count) => count + 1);
      if (isOnboardingRef.current) {
        pendingRevealKey.current = target.revealKey ?? null;
        pendingHeadingFocus.current = false;
        setOnboardingDismissed(true);
        setPage(target.page);
        return;
      }
      switchPageRef.current(target.page, false, target.revealKey ?? null);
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

  async function openGithub() {
    if (openingGithub) return;
    if (!native) {
      window.open(PROJECT_GITHUB_URL, '_blank', 'noopener,noreferrer');
      return;
    }
    if (!snapshot.capabilities.clipboardOpenTarget) return;
    setOpeningGithub(true);
    try { await invoke('settings_open_github'); }
    catch { toast.error(t('settingsOpenLinkFailed')); }
    finally { setOpeningGithub(false); }
  }

  async function openFixedLink(
    key: string,
    commandName: 'settings_open_website' | 'settings_open_releases',
    fallbackUrl: string,
  ) {
    if (openingLink === key) return;
    if (!native) {
      window.open(fallbackUrl, '_blank', 'noopener,noreferrer');
      return;
    }
    if (!snapshot.capabilities.clipboardOpenTarget) return;
    setOpeningLink(key);
    try { await invoke(commandName); }
    catch { toast.error(t('settingsOpenLinkFailed')); }
    finally { setOpeningLink((current) => (current === key ? null : current)); }
  }

  const mountedRef = useRef(true);
  const updateCheckSeqRef = useRef(0);

  const clearUpdateResetTimer = useCallback(() => {
    if (updateResetTimerRef.current !== null) {
      clearTimeout(updateResetTimerRef.current);
      updateResetTimerRef.current = null;
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      updateCheckSeqRef.current += 1;
      clearUpdateResetTimer();
    };
  }, [clearUpdateResetTimer]);

  useEffect(() => {
    if (page !== 'about') {
      updateCheckSeqRef.current += 1;
      clearUpdateResetTimer();
      setCheckingUpdate(false);
      setUpdateCheckFailed(false);
      setUpdateInstallFailed(false);
      setUpdateResult((current) => (current?.status === 'upToDate' ? null : current));
    }
  }, [page, clearUpdateResetTimer]);

  async function checkForUpdates() {
    if (!native || checkingUpdate || installingUpdate) return;
    const seq = ++updateCheckSeqRef.current;
    clearUpdateResetTimer();
    setUpdateCheckFailed(false);
    setUpdateInstallFailed(false);
    setCheckingUpdate(true);
    try {
      const result = await invoke<AppUpdateCheckResult>('app_update_check');
      if (!mountedRef.current || updateCheckSeqRef.current !== seq) return;
      setUpdateResult(result);
      if (result.status === 'upToDate') {
        updateResetTimerRef.current = setTimeout(() => {
          if (!mountedRef.current || updateCheckSeqRef.current !== seq) return;
          setUpdateResult((current) => (current?.status === 'upToDate' ? null : current));
          updateResetTimerRef.current = null;
        }, UPDATE_FEEDBACK_RESET_MS);
      }
    } catch {
      if (!mountedRef.current || updateCheckSeqRef.current !== seq) return;
      setUpdateResult(null);
      setUpdateCheckFailed(true);
      toast.error(t('settingsUpdateCheckFailed'));
      updateResetTimerRef.current = setTimeout(() => {
        if (!mountedRef.current || updateCheckSeqRef.current !== seq) return;
        setUpdateCheckFailed(false);
        updateResetTimerRef.current = null;
      }, UPDATE_FEEDBACK_RESET_MS);
    } finally {
      if (mountedRef.current && updateCheckSeqRef.current === seq) {
        setCheckingUpdate(false);
      }
    }
  }

  async function installOrDownloadUpdate() {
    if (!updateResult || installingUpdate) return;
    if (native && updateResult.canInstall && snapshot.capabilities.autoUpdater && !updateInstallFailed) {
      setInstallingUpdate(true);
      try {
        await invoke('app_update_install');
      } catch {
        setUpdateInstallFailed(true);
        toast.error(t('settingsUpdateInstallFailed'));
      } finally {
        setInstallingUpdate(false);
      }
      return;
    }
    await openFixedLink('releases', 'settings_open_releases', updateResult.releaseUrl || PROJECT_RELEASES_URL);
  }

  async function openSupportEmail() {
    if (openingEmail) return;
    if (!native) {
      window.open(`mailto:${PROJECT_SUPPORT_EMAIL}`, '_blank', 'noopener,noreferrer');
      return;
    }
    if (!snapshot.capabilities.clipboardOpenTarget) return;
    setOpeningEmail(true);
    try { await invoke('settings_open_support_email'); }
    catch { toast.error(t('settingsOpenSupportEmailFailed')); }
    finally { setOpeningEmail(false); }
  }

  async function completeOnboarding(openSettingsAfter: boolean) {
    if (native) {
      try {
        await invoke('onboarding_complete');
      } catch {
        toast.error(t('settingsSaveFailed'));
        return;
      }
    }
    setOnboardingDismissed(true);
    if (!openSettingsAfter) {
      requestWindowClose();
    }
  }

  const pageTitle = t(settingsPageTitleKey(page));
  const activeTabIndex = Math.max(0, TABS.findIndex((tab) => tab.value === page));
  const shortcutWarningText = t(
    shortcutFailureMessageKey(false, snapshot.showInMenuBar, snapshot.capabilities.platform === 'macos'),
  );
  const showTitlebar = snapshot.capabilities.nativeChrome || snapshot.capabilities.platform === 'macos';
  // Cross-platform: Windows WebView2 uses classic layout-taking scrollbars; pair hidden
  // native scrollbars with a zero-shift macOS-style overlay scrollbar.
  const useOverlayScrollbar = snapshot.capabilities.platform === 'windows';

  return <SettingsModalBeamContext.Provider value={suppressActivityBeam}><StorageTaskContext.Provider value={storageTasks}><ClipboardOptionsCacheContext.Provider value={clipboardOptionsCacheRef.current}><div className="settings-shell" data-window-focused={windowFocused ? 'true' : 'false'} data-has-titlebar={showTitlebar ? 'true' : 'false'}>
    {showTitlebar && (
      <header className="settings-titlebar" data-tauri-drag-region />
    )}

    {isOnboarding ? (
      <div className="settings-content-viewport">
        <section id={contentId} className="settings-content" ref={contentRef} aria-label={t('onboardingTitle')}>
          <div ref={pageContentRef} className="settings-page">
            <OnboardingView
              t={t}
              snapshot={snapshot}
              native={native}
              savingLaunch={savingLaunch}
              onToggleLaunchAtLogin={saveLaunchAtLogin}
              onSwitchLocale={async (locale) => { await settingsCommand('locale_set', { locale }); }}
              onRequestAccessibility={async () => { await settingsCommand('permission_request', { permission: 'accessibility' }); }}
              onRequestScreenRecording={async () => { await settingsCommand('permission_request', { permission: 'screenRecording' }); }}
              onComplete={completeOnboarding}
            />
          </div>
        </section>
        {useOverlayScrollbar && (
          <SettingsOverlayScrollbar
            scrollContainerRef={contentRef}
            scrollContentRef={pageContentRef}
            controlsId={contentId}
            resetKey="onboarding"
            scrollLabel={t('scrollNamedAria').replace('{label}', t('onboardingTitle'))}
          />
        )}
      </div>
    ) : <>
    <nav
      className="settings-tabbar"
      data-sliding="true"
      aria-label={t('settings')}
      style={{ '--seg-count': String(TABS.length), '--seg-index': String(activeTabIndex) } as CSSProperties}
    >
      <span className="settings-tabbar-thumb" aria-hidden="true" />
      {TABS.map(({ value, titleKey, icon: Icon }, index) => {
        const label = t(titleKey);
        const selected = page === value;
        const showWarning = value === 'general' && hasShortcutErrors;
        return <button
          key={value}
          ref={(node) => { tabRefs.current[index] = node; }}
          type="button"
          className="settings-tab-btn"
          aria-current={selected ? 'page' : undefined}
          aria-describedby={showWarning ? shortcutWarningId : undefined}
          onClick={() => void switchPage(value, false)}
          onKeyDown={(event) => {
            if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return;
            event.preventDefault();
            const delta = event.key === 'ArrowRight' ? 1 : -1;
            const nextIndex = (index + delta + TABS.length) % TABS.length;
            tabRefs.current[nextIndex]?.focus({ preventScroll: true });
            void switchPage(TABS[nextIndex].value, false);
          }}
        >
          <span className="settings-tab-icon" aria-hidden="true">
            <Icon aria-hidden="true" />
            {showWarning && <span className="settings-tab-warning" aria-hidden="true">
              <AlertTriangle aria-hidden="true" />
            </span>}
          </span>
          <span className="settings-tab-label">{label}</span>
        </button>;
      })}
      {hasShortcutErrors && <span id={shortcutWarningId} className="sr-only">{shortcutWarningText}</span>}
    </nav>

    <div className="settings-content-viewport">
      <section
        key={page}
        id={contentId}
        ref={contentRef}
        className="settings-content"
        role="region"
        aria-labelledby="settings-page-title"
      >
        <div
          ref={pageContentRef}
          className="settings-page"
          data-page={page}
          data-entering={hasSwitchedPageRef.current ? 'true' : undefined}
        >
        <h1 id="settings-page-title" ref={headingRef} tabIndex={-1} className="sr-only">{pageTitle}</h1>

        {page === 'general' && <div className="settings-sections">
          <section aria-labelledby="settings-startup-heading">
            <div className="settings-section-heading">
              <h2 id="settings-startup-heading">{t('settingsStartupHeading')}</h2>
            </div>
            <div className="settings-group">
              <div className="settings-search-row" data-setting-key="general.locale">
                <SettingsField label={t('interfaceLanguage')}>
                  {native && snapshot.storageError ? <span className="settings-badge">{t('storageUnavailable')}</span> :
                    <SearchableDropdown
                      id="interface-language"
                      value={snapshot.locale}
                      onChange={(locale) => void settingsCommand('locale_set', { locale: locale as Locale })}
                      label={t('interfaceLanguage')}
                      items={[{ code: 'en', name: 'English' }, { code: 'zh-CN', name: '简体中文' }]}
                      open={openLanguage}
                      onOpenChange={setOpenLanguage}
                      t={t}
                      side="bottom"
                      align="end"
                      searchable={false}
                      settings
                    />}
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
            </div>
          </section>

          <GlobalShortcutsSection t={t} snapshot={snapshot} native={native} />

          <SystemPermissionsSection t={t} snapshot={snapshot} command={settingsCommand} native={native} />
        </div>}

        {page === 'appearance' && <AppearanceSettings t={t} snapshot={snapshot} command={settingsCommand} native={native} activity={activity} />}

        {page === 'clipboard' && <ClipboardTabSettings t={t} snapshot={snapshot} command={settingsCommand} native={native} activity={activity} />}

        {page === 'ignore' && <IgnoreTabSettings t={t} snapshot={snapshot} native={native} activity={activity} initialSubTab={ignoreSubTab} />}

        {page === 'translation' && <TranslationSettings t={t} snapshot={snapshot} command={settingsCommand} native={native} />}

        {page === 'data' && <div className="settings-sections clipboard-settings">
          <HistoryStorageSettings
            t={t}
            available={canManageRecords}
            storageUnavailable={Boolean(snapshot.storageError)}
            locale={resolveLanguage(snapshot.locale)}
            activity={activity}
            refreshSignal={storageRefreshSignal}
          />
        </div>}

        {page === 'about' && <div className="settings-sections settings-about-page">
          <section className="settings-about-canvas" aria-labelledby="settings-about-links-heading">
            <h2 id="settings-about-links-heading" className="sr-only">{t('settingsAboutNamiHeading')}</h2>
            <div className="settings-about-main">
              <div className="settings-about-hero">
                <AboutBrandLogo className="settings-about-logo" />
                <h2 className="sr-only">Nami</h2>
                <p className="settings-about-ver-line">
                  <span>{t('settingsVersionLabel')}</span>
                  <span>{appVersion}</span>
                </p>
                <div className="settings-about-links">
                  <button
                    type="button"
                    className="settings-about-link"
                    disabled={native && !snapshot.capabilities.clipboardOpenTarget}
                    aria-disabled={openingLink === 'website' || undefined}
                    onClick={() => void openFixedLink('website', 'settings_open_website', PROJECT_WEBSITE_URL)}
                  >
                    {t('settingsWebsite')}
                  </button>
                  <span className="settings-about-sep" aria-hidden="true">|</span>
                  <button
                    type="button"
                    className="settings-about-link"
                    disabled={native && !snapshot.capabilities.clipboardOpenTarget}
                    aria-disabled={openingGithub || undefined}
                    onClick={() => void openGithub()}
                  >
                    {t('settingsGithub')}
                  </button>
                  <span className="settings-about-sep" aria-hidden="true">|</span>
                  <button
                    type="button"
                    className="settings-about-link"
                    disabled={native && !snapshot.capabilities.clipboardOpenTarget}
                    aria-disabled={openingEmail || undefined}
                    onClick={() => void openSupportEmail()}
                  >
                    {t('settingsSupportContact')}
                  </button>
                </div>
              </div>

              {(native || updateResult?.status === 'available') && (
                <div className="settings-about-update-area">
                  {updateResult?.status === 'available' ? (
                    <div className="settings-about-update-banner" role="status">
                      <div className="settings-about-update-copy">
                        <span className="settings-about-update-title">
                          {t('settingsUpdateAvailable').replace('{version}', updateResult.latestVersion)}
                        </span>
                      </div>
                      <button
                        type="button"
                        className="settings-action settings-about-update-install"
                        disabled={installingUpdate || openingLink === 'releases'}
                        onClick={() => void installOrDownloadUpdate()}
                      >
                        <Download size={12} strokeWidth={2} aria-hidden="true" />
                        <span>
                          {installingUpdate
                            ? t('settingsUpdatingNow')
                            : updateResult.canInstall && snapshot.capabilities.autoUpdater && !updateInstallFailed
                              ? t('settingsUpdateNow')
                              : t('settingsDownloadUpdate')}
                        </span>
                      </button>
                    </div>
                  ) : (
                    <button
                      type="button"
                      className="settings-action settings-about-update-btn"
                      data-state={
                        updateResult?.status === 'upToDate'
                          ? 'uptodate'
                          : updateCheckFailed
                            ? 'error'
                            : undefined
                      }
                      disabled={checkingUpdate || installingUpdate}
                      onClick={() => void checkForUpdates()}
                    >
                      {checkingUpdate ? (
                        <>
                          <RefreshCw size={12} strokeWidth={1.9} className="settings-spin" aria-hidden="true" />
                          <span>{t('settingsCheckingUpdates')}</span>
                        </>
                      ) : updateResult?.status === 'upToDate' ? (
                        <>
                          <Check size={12} strokeWidth={2.2} aria-hidden="true" />
                          <span>{t('settingsUpToDate')}</span>
                        </>
                      ) : updateCheckFailed ? (
                        <span>{t('settingsUpdateCheckFailedShort')}</span>
                      ) : (
                        <span>{t('settingsCheckUpdates')}</span>
                      )}
                    </button>
                  )}
                </div>
              )}
            </div>

            <p className="settings-about-copyright">Copyright © 2026 aihaipeng</p>
          </section>
        </div>}
      </div>
      </section>
      {useOverlayScrollbar && (
        <SettingsOverlayScrollbar
          scrollContainerRef={contentRef}
          scrollContentRef={pageContentRef}
          controlsId={contentId}
          resetKey={page}
          scrollLabel={t('scrollNamedAria').replace('{label}', pageTitle)}
        />
      )}
    </div>
    </>}

    <SettingsToastHost />
    <ActionTooltipHost />
  </div></ClipboardOptionsCacheContext.Provider></StorageTaskContext.Provider></SettingsModalBeamContext.Provider>;
}
