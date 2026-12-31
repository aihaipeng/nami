import { editsText, listenForModifierTaps, matchesBinding } from './shared/shortcuts';
import { installWindowMoveGuard } from './shared/windowMoveGuard';
import { Suspense, useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { DEFAULT_WINDOW_OPACITY, initialSnapshot, normalizeWindowOpacity, resolveWindowTintAlpha, translationShortcutEnabled, type AppearanceMode, type AppSnapshot, type Locale, type MenuBarIcon, type ThemeId, type TranslationPreferences, type WallpaperItem, type WallpaperStatePayload, type WindowPositionMode, type WindowState, type WindowTarget } from './shared/contracts';
import type { BookmarkGroup } from './shared/bookmarks';
import { DEFAULT_THEME_ID, normalizeThemeId } from './themes';
import { setRuntimeProviderLanguages } from './shared/runtimeLanguages';
import { resolveLanguage, translator } from './shared/i18n';
import { Waves } from 'lucide-react';
import { cn } from './lib/utils';
import { ActivityBeam, type ActivityTracker } from './shared/ActivityBeam';
import { ClipboardDetailHost, ClipboardHost, lazyView, loadClipboardDetail, loadClipboardDetailHost, loadClipboardHost, loadRecordsWorkspace, RecordsWorkspace } from './shared/lazyView';

const [Translation, loadTranslation] = lazyView(() => import('./translation/Translation').then((module) => ({ default: module.Translation })));
const [Settings, loadSettings] = lazyView(() => import('./settings/Settings').then((module) => ({ default: module.Settings })));

function preloadTarget(target: ViewTarget) {
  if (target === 'translation') return loadTranslation();
  if (target === 'clipboard') return loadRecordsWorkspace();
  if (target === 'clipboard-detail') return Promise.all([loadClipboardDetailHost(), loadClipboardDetail()]);
  return loadSettings();
}

type ClipboardBindingChange = { binding: AppSnapshot['clipboardBinding']; enabled: boolean; shortcutErrors: string[] };

export const native = isTauri();
document.documentElement.dataset.native = String(native);

type ViewTarget = WindowTarget | 'clipboard-detail';

function currentTarget(): ViewTarget {
  const value = native ? getCurrentWebview().label : new URLSearchParams(location.search).get('window');
  return value === 'clipboard' || value === 'clipboard-detail' || value === 'settings' ? value : 'translation';
}

function hasNativeWindowBackdrop(capabilities: AppSnapshot['capabilities']): boolean {
  return native && capabilities.platform === 'windows';
}

function applyWindowTintAlpha(opacity: number, hasWallpaper = false, hasNativeBackdrop = false) {
  document.documentElement.style.setProperty(
    '--window-tint-alpha',
    String(resolveWindowTintAlpha(opacity, hasWallpaper, hasNativeBackdrop)),
  );
}

function effectiveThemeId(theme: ThemeId, activeWallpaperId: string | null | undefined): ThemeId {
  return activeWallpaperId ? DEFAULT_THEME_ID : normalizeThemeId(theme);
}

function activeWallpaperImageUrl(
  wallpapers: readonly WallpaperItem[] | undefined,
  activeWallpaperId: string | null | undefined,
): string | null {
  if (!activeWallpaperId || !wallpapers?.length) return null;
  return wallpapers.find((item) => item.id === activeWallpaperId)?.imageUrl ?? null;
}

function sameWindowStateForTarget(
  target: ViewTarget,
  nativeHistory: boolean,
  current: WindowState,
  next: WindowState,
): boolean {
  if (target === 'settings') return true;
  if (target === 'translation') {
    return current.standaloneTranslationVisible === next.standaloneTranslationVisible
      && current.standaloneFocus === next.standaloneFocus
      && current.translationPinned === next.translationPinned
      && current.translationWidth === next.translationWidth
      && current.translationListWidth === next.translationListWidth
      && current.translationDetailWidth === next.translationDetailWidth
      && current.translationResizePane === next.translationResizePane
      && current.clipboardWidth === next.clipboardWidth;
  }
  const commonSame = current.recordsBrowsing === next.recordsBrowsing
    && current.recordsEditorOpen === next.recordsEditorOpen
    && current.clipboardDetailId === next.clipboardDetailId
    && current.clipboardDetailTranslate === next.clipboardDetailTranslate
    && current.clipboardDetailDerived === next.clipboardDetailDerived
    && current.recordsSession === next.recordsSession
    && current.recordsFocus === next.recordsFocus
    && current.clipboardVisible === next.clipboardVisible
    && current.clipboardDetailVisible === next.clipboardDetailVisible
    && current.clipboardDetailSide === next.clipboardDetailSide
    && current.clipboardPinned === next.clipboardPinned
    && current.clipboardWidth === next.clipboardWidth
    && current.clipboardDetailWidth === next.clipboardDetailWidth;
  if (!commonSame) return false;
  // macOS native list webview never reads detail reveal revision or pane extents, so skip
  // re-rendering the entire list view during detail expand/collapse animation updates.
  if (target === 'clipboard' && nativeHistory) return true;
  const rightOpenSame = (current.rightExtent > 0) === (next.rightExtent > 0);
  if (target === 'clipboard-detail') {
    return current.detailRevealRevision === next.detailRevealRevision && rightOpenSame;
  }
  return current.detailRevealRevision === next.detailRevealRevision
    && current.clipboardExtent === next.clipboardExtent
    && rightOpenSame;
}

function sameRefreshedSnapshot(current: AppSnapshot, refreshed: AppSnapshot): boolean {
  return current.launchAtLogin === refreshed.launchAtLogin
    && current.showInMenuBar === refreshed.showInMenuBar
    && current.menuBarIcon === refreshed.menuBarIcon
    && current.showRecentCopyInMenuBar === refreshed.showRecentCopyInMenuBar
    && (current.onboardingCompleted ?? true) === (refreshed.onboardingCompleted ?? true)
    && current.shortcutsDisabled === refreshed.shortcutsDisabled
    && current.appearance === refreshed.appearance
    && current.theme === refreshed.theme
    && current.activeWallpaperId === refreshed.activeWallpaperId
    && current.windowOpacity === refreshed.windowOpacity
    && JSON.stringify(current.wallpapers) === JSON.stringify(refreshed.wallpapers)
    && current.windowPositionMode === refreshed.windowPositionMode
    && current.accessibility === refreshed.accessibility
    && current.screenRecording === refreshed.screenRecording
    && current.fullDiskAccess === refreshed.fullDiskAccess
    && current.locale === refreshed.locale
    && current.translationEngine === refreshed.translationEngine
    && current.storageError === refreshed.storageError
    && current.clipboardCaptureEnabled === refreshed.clipboardCaptureEnabled
    && JSON.stringify(current.capabilities) === JSON.stringify(refreshed.capabilities)
    && JSON.stringify(current.shortcutErrors) === JSON.stringify(refreshed.shortcutErrors)
    && JSON.stringify(current.translationPreferences) === JSON.stringify(refreshed.translationPreferences);
}

export default function App() {
  const [target, setTarget] = useState<ViewTarget>(currentTarget);
  const targetRef = useRef(target);
  targetRef.current = target;
  const [snapshot, setSnapshot] = useState<AppSnapshot>(initialSnapshot);
  const [connected, setConnected] = useState(!native);
  const [error, setError] = useState(false);
  const [confirmStorageReset, setConfirmStorageReset] = useState(false);
  const [resettingStorage, setResettingStorage] = useState(false);
  const [storageActionError, setStorageActionError] = useState<'openDir' | 'reset' | null>(null);
  const [connectAttempt, setConnectAttempt] = useState(0);
  const [pending, setPending] = useState(0);
  const [beamSuppressed, setBeamSuppressed] = useState(0);
  const previewThemeOpacitiesRef = useRef<Record<string, number>>({});
  const permissionsEpochRef = useRef(0);
  const snapshotRequestSeqRef = useRef(0);
  const appliedSnapshotSeqRef = useRef(0);
  const t = translator(snapshot.locale);

  useEffect(listenForModifierTaps, []);
  useEffect(installWindowMoveGuard, []);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const removers: (() => void)[] = [];
    let latestWindow: WindowState | undefined;
    let latestLocale: Locale | undefined;
    let latestAppearance: AppearanceMode | undefined;
    let latestTheme: ThemeId | undefined;
    let latestWallpaperState: WallpaperStatePayload | undefined;
    let latestWindowOpacity: number | undefined;
    let latestWindowPositionMode: WindowPositionMode | undefined;
    let latestEngine: AppSnapshot['translationEngine'] | undefined;
    let latestPreferences: TranslationPreferences | undefined;
    let latestCapture: boolean | undefined;
    let latestRecordingTypes: AppSnapshot['clipboardRecordingTypes'] | undefined;
    let latestClipboardControls: AppSnapshot['clipboardControls'] | undefined;
    let latestBookmarkGroups: BookmarkGroup[] | undefined;
    let latestClipboardBinding: ClipboardBindingChange | undefined;
    let latestLaunchAtLogin: boolean | undefined;
    let latestMenuBarIcon: MenuBarIcon | undefined;
    let latestShowRecentCopyInMenuBar: boolean | undefined;
    let latestShortcutsDisabled: boolean | undefined;
    let latestOnboardingCompleted: boolean | undefined;
    let latestPermissions: Pick<AppSnapshot, 'accessibility' | 'screenRecording' | 'fullDiskAccess'> | undefined;
    async function connect() {
      const viewChunk = preloadTarget(currentTarget());
      viewChunk.catch(() => undefined);
      const coalesceEvent = (eventName: string) => {
        let scheduled = false;
        let rafId = 0;
        removers.push(() => {
          if (scheduled) cancelAnimationFrame(rafId);
        });
        return () => {
          if (!scheduled) {
            window.dispatchEvent(new Event(eventName));
            scheduled = true;
            rafId = requestAnimationFrame(() => {
              scheduled = false;
            });
          }
        };
      };
      const subscriptions = [
        () => getCurrentWindow().onMoved(coalesceEvent('nami:window-moved')),
        () => getCurrentWindow().onResized(coalesceEvent('nami:window-resized')),
        () => listen<AppSnapshot['translationEngine']>('translation_engine_changed', ({ payload }) => {
          latestEngine = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, translationEngine: payload, translationPreferences: { ...current.translationPreferences, engine: payload } }));
        }),
        () => listen<TranslationPreferences>('translation_preferences_changed', ({ payload }) => {
          latestPreferences = payload;
          latestEngine = payload.engine;
          if (!disposed) setSnapshot((current) => ({ ...current, translationEngine: payload.engine, translationPreferences: payload }));
        }),
        () => listen<boolean>('clipboard_capture_changed', ({ payload }) => { latestCapture = payload; if (!disposed) setSnapshot((current) => ({ ...current, clipboardCaptureEnabled: payload })); }),
        () => listen<boolean>('launch_at_login_changed', ({ payload }) => { latestLaunchAtLogin = payload; if (!disposed) setSnapshot((current) => ({ ...current, launchAtLogin: payload })); }),
        () => listen<MenuBarIcon>('menu_bar_icon_changed', ({ payload }) => {
          latestMenuBarIcon = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, menuBarIcon: payload, showInMenuBar: payload !== 'hidden' }));
        }),
        () => listen<boolean>('show_recent_copy_in_menu_bar_changed', ({ payload }) => { latestShowRecentCopyInMenuBar = payload; if (!disposed) setSnapshot((current) => ({ ...current, showRecentCopyInMenuBar: payload })); }),
        () => listen<boolean>('shortcuts_disabled_changed', ({ payload }) => { latestShortcutsDisabled = payload; if (!disposed) setSnapshot((current) => ({ ...current, shortcutsDisabled: payload })); }),
        () => listen<AppSnapshot['clipboardRecordingTypes']>('clipboard_recording_types_changed', ({ payload }) => {
          latestRecordingTypes = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, clipboardRecordingTypes: payload }));
        }),
        () => listen<ClipboardBindingChange>('clipboard_binding_changed', ({ payload }) => {
          latestClipboardBinding = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, clipboardBinding: payload.binding, clipboardShortcutEnabled: payload.enabled, shortcutErrors: payload.shortcutErrors }));
        }),
        () => listen<AppSnapshot['clipboardControls']>('clipboard_controls_changed', ({ payload }) => {
          latestClipboardControls = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, clipboardControls: payload }));
        }),
        () => listen<BookmarkGroup[]>('bookmark_groups_changed', ({ payload }) => {
          latestBookmarkGroups = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, bookmarkGroups: payload }));
        }),
        () => listen<boolean>('onboarding_completed_changed', ({ payload }) => {
          latestOnboardingCompleted = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, onboardingCompleted: payload }));
        }),
        () => listen<Pick<AppSnapshot, 'accessibility' | 'screenRecording' | 'fullDiskAccess'>>('permissions_changed', ({ payload }) => {
          latestPermissions = payload;
          permissionsEpochRef.current += 1;
          if (!disposed) {
            setSnapshot((current) => (
              current.accessibility === payload.accessibility
              && current.screenRecording === payload.screenRecording
              && current.fullDiskAccess === payload.fullDiskAccess
                ? current
                : { ...current, ...payload }
            ));
          }
        }),
        () => listen<string | null>('storage_error', ({ payload }) => {
          if (!disposed) {
            setSnapshot((current) => ({ ...current, storageError: payload ?? null }));
            if (payload === null) {
              setConfirmStorageReset(false);
              setStorageActionError(null);
              const reqSeq = ++snapshotRequestSeqRef.current;
              const startPermEpoch = permissionsEpochRef.current;
              void invoke<AppSnapshot>('app_snapshot').then((fresh) => {
                if (disposed || reqSeq < appliedSnapshotSeqRef.current) return;
                appliedSnapshotSeqRef.current = reqSeq;
                setSnapshot((current) => {
                  const next = permissionsEpochRef.current !== startPermEpoch
                    ? { ...fresh, accessibility: current.accessibility, screenRecording: current.screenRecording, fullDiskAccess: current.fullDiskAccess }
                    : fresh;
                  return {
                    ...next,
                    window: current.window,
                    menuBarIcon: next.menuBarIcon ?? (next.showInMenuBar ? 'default' : 'hidden'),
                    wallpapers: next.wallpapers ?? [],
                    activeWallpaperId: next.activeWallpaperId ?? null,
                    windowOpacity: normalizeWindowOpacity(next.windowOpacity),
                    bookmarkGroups: next.bookmarkGroups ?? [],
                  };
                });
              }).catch(() => {});
            }
          }
        }),
        () => listen('layout_error', () => { if (!disposed) setError(true); }),
        () => listen<WindowState>('window_state', ({ payload }) => {
          latestWindow = payload;
          if (!disposed) {
            setSnapshot((current) => (
              sameWindowStateForTarget(
                targetRef.current,
                current.capabilities.nativeHistory,
                current.window,
                payload,
              ) ? current : { ...current, window: payload }
            ));
          }
        }),
        () => listen<Locale>('locale_changed', ({ payload }) => {
          latestLocale = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, locale: payload }));
        }),
        () => listen<AppearanceMode>('appearance_changed', ({ payload }) => {
          latestAppearance = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, appearance: payload }));
        }),
        () => listen<ThemeId>('theme_changed', ({ payload }) => {
          latestTheme = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, theme: payload }));
        }),
        () => listen<WallpaperStatePayload>('wallpaper_state_changed', ({ payload }) => {
          latestWallpaperState = payload;
          if (!disposed) {
            setSnapshot((current) => ({
              ...current,
              wallpapers: payload.wallpapers ?? [],
              activeWallpaperId: payload.activeWallpaperId ?? null,
            }));
          }
        }),
        () => listen<number>('window_opacity_changed', ({ payload }) => {
          const normalized = normalizeWindowOpacity(payload);
          latestWindowOpacity = normalized;
          if (!disposed) setSnapshot((current) => ({ ...current, windowOpacity: normalized }));
        }),
        () => listen<WindowPositionMode>('window_position_mode_changed', ({ payload }) => {
          latestWindowPositionMode = payload;
          if (!disposed) setSnapshot((current) => ({ ...current, windowPositionMode: payload }));
        }),
      ];
      const settled = await Promise.allSettled(subscriptions.map((subscribe) => subscribe()));
      let failed: unknown = null;
      for (const result of settled) {
        if (result.status === 'fulfilled') removers.push(result.value);
        else failed ??= result.reason;
      }
      if (disposed || failed !== null) {
        removers.splice(0).forEach((remove) => remove());
        if (failed !== null) throw failed;
        return;
      }
      try {
        await viewChunk;
        const permEpochBeforeSnapshot = permissionsEpochRef.current;
        const data = await invoke<AppSnapshot>('app_snapshot');
        if (currentTarget() === 'clipboard' && !data.capabilities.nativeHistory) {
          await loadClipboardHost();
        }
        if (!disposed) {
          const resolvedAppearance = latestAppearance ?? data.appearance;
          const resolvedTheme = latestTheme ?? data.theme;
          const resolvedWallpapers = latestWallpaperState?.wallpapers ?? data.wallpapers ?? [];
          const resolvedActiveWallpaperId = latestWallpaperState
            ? latestWallpaperState.activeWallpaperId
            : (data.activeWallpaperId ?? null);
          const resolvedWindowOpacity = normalizeWindowOpacity(latestWindowOpacity ?? data.windowOpacity);
          setRuntimeProviderLanguages('apple', data.appleLanguages);
          document.documentElement.dataset.platform = data.capabilities.platform;
          document.documentElement.dataset.nativeMaterial = String(data.capabilities.nativeMaterial);
          document.documentElement.dataset.nativeHistory = String(data.capabilities.nativeHistory);
          document.documentElement.dataset.appearance = resolvedAppearance ?? 'system';
          document.documentElement.dataset.theme = effectiveThemeId(resolvedTheme, resolvedActiveWallpaperId);
          applyWindowTintAlpha(
            resolvedWindowOpacity,
            Boolean(resolvedActiveWallpaperId),
            hasNativeWindowBackdrop(data.capabilities),
          );
          const resolvedMenuBarIcon = latestMenuBarIcon ?? data.menuBarIcon ?? (data.showInMenuBar ? 'default' : 'hidden');
          const newerPermissions = permissionsEpochRef.current !== permEpochBeforeSnapshot ? latestPermissions : undefined;
          setSnapshot({ ...data, ...(newerPermissions ?? {}), launchAtLogin: latestLaunchAtLogin ?? data.launchAtLogin, showInMenuBar: resolvedMenuBarIcon !== 'hidden', menuBarIcon: resolvedMenuBarIcon, showRecentCopyInMenuBar: latestShowRecentCopyInMenuBar ?? data.showRecentCopyInMenuBar, shortcutsDisabled: latestShortcutsDisabled ?? data.shortcutsDisabled, onboardingCompleted: latestOnboardingCompleted ?? data.onboardingCompleted, appearance: resolvedAppearance, theme: resolvedTheme, wallpapers: resolvedWallpapers, activeWallpaperId: resolvedActiveWallpaperId, windowOpacity: resolvedWindowOpacity, windowPositionMode: latestWindowPositionMode ?? data.windowPositionMode, clipboardControls: latestClipboardControls ?? data.clipboardControls, bookmarkGroups: latestBookmarkGroups ?? data.bookmarkGroups ?? [], clipboardCaptureEnabled: latestCapture ?? data.clipboardCaptureEnabled, clipboardRecordingTypes: latestRecordingTypes ?? data.clipboardRecordingTypes, clipboardBinding: latestClipboardBinding ? latestClipboardBinding.binding : data.clipboardBinding, clipboardShortcutEnabled: latestClipboardBinding?.enabled ?? data.clipboardShortcutEnabled, shortcutErrors: latestClipboardBinding?.shortcutErrors ?? data.shortcutErrors, locale: latestLocale ?? data.locale, translationEngine: latestEngine ?? data.translationEngine, translationPreferences: latestPreferences ?? data.translationPreferences, window: latestWindow ?? data.window });
          setConnected(true);
        }
      } catch (err) {
        removers.splice(0).forEach((remove) => remove());
        throw err;
      }
    }
    void connect().catch(() => { if (!disposed) setError(true); });
    return () => { disposed = true; removers.splice(0).forEach((remove) => remove()); };
  }, [connectAttempt]);

  useEffect(() => {
    if (connected) {
      document.documentElement.dataset.platform = snapshot.capabilities.platform;
      document.documentElement.dataset.nativeMaterial = String(snapshot.capabilities.nativeMaterial);
      document.documentElement.dataset.nativeHistory = String(snapshot.capabilities.nativeHistory);
    }
  }, [connected, snapshot.capabilities]);

  useLayoutEffect(() => {
    document.documentElement.dataset.window = target;
    return () => {
      delete document.documentElement.dataset.window;
    };
  }, [target]);

  useEffect(() => {
    document.documentElement.lang = resolveLanguage(snapshot.locale);
    document.title = snapshot.capabilities.platform === 'windows'
      ? 'Nami'
      : `Nami · ${t(target === 'clipboard-detail' ? 'clipboard' : target)}`;
  }, [snapshot.locale, snapshot.capabilities.platform, target, t]);

  useLayoutEffect(() => {
    document.documentElement.dataset.appearance = snapshot.appearance ?? 'system';
  }, [snapshot.appearance]);

  useLayoutEffect(() => {
    document.documentElement.dataset.theme = effectiveThemeId(snapshot.theme, snapshot.activeWallpaperId);
  }, [snapshot.theme, snapshot.activeWallpaperId]);

  useLayoutEffect(() => {
    const wpUrl = (!snapshot.capabilities.nativeMaterial && target !== 'settings')
      ? activeWallpaperImageUrl(snapshot.wallpapers, snapshot.activeWallpaperId)
      : null;
    if (wpUrl) {
      document.documentElement.dataset.hasWallpaper = 'true';
      document.documentElement.style.setProperty('--wallpaper-image', `url("${wpUrl.replace(/["\\]/g, '\\$&')}")`);
    } else {
      delete document.documentElement.dataset.hasWallpaper;
      document.documentElement.style.removeProperty('--wallpaper-image');
    }
    applyWindowTintAlpha(
      snapshot.windowOpacity,
      Boolean(snapshot.activeWallpaperId),
      hasNativeWindowBackdrop(snapshot.capabilities),
    );
  }, [snapshot.capabilities.nativeMaterial, snapshot.capabilities.platform, snapshot.windowOpacity, snapshot.activeWallpaperId, snapshot.wallpapers, target]);

  const command = useCallback(async (name: string, args?: Record<string, unknown>) => {
    setError(false);
    if (!native) {
      const rightExtentFor = (window: WindowState) => {
        if (!window.clipboardVisible) return 0;
        return window.clipboardDetailVisible ? window.clipboardDetailWidth : 0;
      };
      if (name === 'clipboard_details_select') setSnapshot((value) => {
        const nextId = (args?.recordId as string | null | undefined) ?? null;
        return {
          ...value,
          window: {
            ...value.window,
            clipboardDetailId: nextId,
            ...(value.window.clipboardDetailId !== nextId ? { clipboardDetailTranslate: false, clipboardDetailDerived: false } : {}),
          },
        };
      });
      if (name === 'records_details_toggle') setSnapshot((value) => {
        const recordId = args?.recordId as string | undefined;
        const visible = !value.window.clipboardDetailVisible || Boolean(recordId && value.window.clipboardDetailId !== recordId);
        const next: WindowState = { ...value.window, clipboardVisible: true, clipboardDetailVisible: visible, clipboardDetailTranslate: false, clipboardDetailDerived: false, clipboardExtent: value.window.clipboardWidth, recordsBrowsing: true, ...(recordId ? { clipboardDetailId: recordId } : {}) };
        return { ...value, window: { ...next, rightExtent: rightExtentFor(next) } };
      });
      if (name === 'clipboard_detail_mode_exit') setSnapshot((value) => ({
        ...value,
        window: {
          ...value.window,
          clipboardDetailTranslate: false,
        },
      }));
      if (name === 'clipboard_detail_mode_forget') return;
      if (name === 'records_editor_escape') return;
      if (name === 'clipboard_width_set') setSnapshot((value) => {
        const width = Math.min(720, Math.max(280, Number(args?.width)));
        return { ...value, window: { ...value.window, clipboardWidth: width, clipboardExtent: value.window.clipboardVisible ? width : 0 } };
      });
      if (name === 'window_pin') setSnapshot((value) => ({ ...value, window: { ...value.window, [args?.region === 'clipboard' ? 'clipboardPinned' : 'translationPinned']: Boolean(args?.pinned) } }));
      if (name === 'records_open_focus_set') setSnapshot((value) => ({ ...value, clipboardControls: { ...value.clipboardControls, recordsOpenFocus: args?.focus as 'search' | 'list' } }));
      if (name === 'locale_set') setSnapshot((value) => ({ ...value, locale: args?.locale as Locale }));
      if (name === 'appearance_set') setSnapshot((value) => ({ ...value, appearance: args?.mode as AppearanceMode }));
      if (name === 'theme_set') setSnapshot((value) => {
        const nextTheme = normalizeThemeId(args?.theme as string | undefined);
        const nextOpacity = previewThemeOpacitiesRef.current[nextTheme] ?? DEFAULT_WINDOW_OPACITY;
        return { ...value, theme: nextTheme, activeWallpaperId: null, windowOpacity: nextOpacity };
      });
      if (name === 'window_opacity_preview' || name === 'window_opacity_set') setSnapshot((value) => {
        const nextOpacity = normalizeWindowOpacity(args?.opacity);
        if (name === 'window_opacity_set') {
          if (value.activeWallpaperId) {
            return {
              ...value,
              windowOpacity: nextOpacity,
              wallpapers: value.wallpapers.map((item) => (
                item.id === value.activeWallpaperId ? { ...item, opacity: nextOpacity } : item
              )),
            };
          }
          previewThemeOpacitiesRef.current[normalizeThemeId(value.theme)] = nextOpacity;
        }
        return { ...value, windowOpacity: nextOpacity };
      });
      if (name === 'wallpaper_select') setSnapshot((value) => {
        const id = String(args?.id ?? '');
        const found = value.wallpapers.find((item) => item.id === id);
        if (!found) return value;
        return { ...value, activeWallpaperId: id, windowOpacity: found.opacity };
      });
      if (name === 'wallpaper_delete') setSnapshot((value) => {
        const id = String(args?.id ?? '');
        const removedIndex = value.wallpapers.findIndex((item) => item.id === id);
        if (removedIndex < 0) return value;
        const nextWallpapers = value.wallpapers.filter((item) => item.id !== id);
        if (value.activeWallpaperId !== id) return { ...value, wallpapers: nextWallpapers };
        if (nextWallpapers.length > 0) {
          const fallbackIndex = Math.min(Math.max(0, removedIndex - 1), nextWallpapers.length - 1);
          const nextWallpaper = nextWallpapers[fallbackIndex];
          return { ...value, wallpapers: nextWallpapers, activeWallpaperId: nextWallpaper.id, windowOpacity: nextWallpaper.opacity };
        }
        const fallbackOpacity = previewThemeOpacitiesRef.current[DEFAULT_THEME_ID] ?? DEFAULT_WINDOW_OPACITY;
        return { ...value, wallpapers: nextWallpapers, activeWallpaperId: null, theme: DEFAULT_THEME_ID, windowOpacity: fallbackOpacity };
      });
      if (name === 'wallpaper_commit') setSnapshot((value) => {
        const item = args?.item as WallpaperItem | undefined;
        if (!item) return value;
        return { ...value, wallpapers: [...value.wallpapers, item], activeWallpaperId: item.id, windowOpacity: item.opacity };
      });
      if (name === 'window_position_mode_set') setSnapshot((value) => ({ ...value, windowPositionMode: args?.mode as WindowPositionMode }));
      if (name === 'translation_preferences_set') setSnapshot((value) => {
        const current = value.translationPreferences;
        const primaryArg = args?.primaryLanguage as string | undefined;
        const secondaryArg = args?.secondaryLanguage as string | undefined;
        const swapped: Partial<TranslationPreferences> = {};
        if (primaryArg && !secondaryArg && primaryArg === current.secondaryLanguage) {
          swapped.secondaryLanguage = current.primaryLanguage;
        } else if (secondaryArg && !primaryArg && secondaryArg === current.primaryLanguage) {
          swapped.primaryLanguage = current.secondaryLanguage;
        }
        const next = { ...current, ...args, ...swapped, engine: (args?.engine as TranslationPreferences['engine']) ?? current.engine };
        return { ...value, translationEngine: next.engine, translationPreferences: next };
      });
      if (name === 'window_show') {
        const nextTarget = args?.target as WindowTarget;
        if (nextTarget === 'settings') {
          const requestedPage = typeof args?.page === 'string' ? args.page : undefined;
          setSnapshot((value) => ({ ...value, initialSettingsPage: requestedPage }));
        }
        setTarget(nextTarget);
        if (nextTarget === 'translation') setSnapshot((value) => ({
          ...value,
          window: { ...value.window, standaloneTranslationVisible: true },
        }));
        if (nextTarget === 'clipboard') setSnapshot((value) => {
          const next: WindowState = { ...value.window, clipboardVisible: true, clipboardExtent: value.window.clipboardWidth };
          return { ...value, window: { ...next, rightExtent: rightExtentFor(next) } };
        });
      }
      if (name === 'window_hide') setSnapshot((value) => {
        const next: WindowState = args?.region === 'clipboard'
          ? { ...value.window, clipboardVisible: false, clipboardDetailVisible: false, clipboardDetailTranslate: false, clipboardExtent: 0 }
          : { ...value.window, standaloneTranslationVisible: false };
        return { ...value, window: { ...next, rightExtent: rightExtentFor(next) } };
      });
      return;
    }
    const silent = name === 'app_snapshot' && Boolean(args?.silent);
    const permissionsOnly = name === 'app_snapshot' && Boolean(args?.permissionsOnly);
    const refreshesSnapshot = name === 'permission_request' || name === 'app_snapshot';
    if (refreshesSnapshot && !silent) setPending((count) => count + 1);
    try {
      let reqSeq = 0;
      let startPermEpoch = permissionsEpochRef.current;
      let refreshed: AppSnapshot | null = null;
      if (name === 'app_snapshot') {
        reqSeq = ++snapshotRequestSeqRef.current;
        refreshed = await invoke<AppSnapshot>('app_snapshot');
      } else {
        await invoke(name, args);
        if (refreshesSnapshot) {
          reqSeq = ++snapshotRequestSeqRef.current;
          startPermEpoch = permissionsEpochRef.current;
          refreshed = await invoke<AppSnapshot>('app_snapshot');
        }
      }
      if (refreshed && reqSeq >= appliedSnapshotSeqRef.current) {
        appliedSnapshotSeqRef.current = reqSeq;
        setSnapshot((current) => {
          const keepPermissions = permissionsEpochRef.current !== startPermEpoch;
          if (permissionsOnly) {
            const nextPermissions = keepPermissions
              ? {
                  accessibility: current.accessibility,
                  screenRecording: current.screenRecording,
                  fullDiskAccess: current.fullDiskAccess,
                }
              : {
                  accessibility: refreshed.accessibility,
                  screenRecording: refreshed.screenRecording,
                  fullDiskAccess: refreshed.fullDiskAccess,
                };
            const sameCapabilities = JSON.stringify(current.capabilities) === JSON.stringify(refreshed.capabilities);
            return sameCapabilities
              && current.accessibility === nextPermissions.accessibility
              && current.screenRecording === nextPermissions.screenRecording
              && current.fullDiskAccess === nextPermissions.fullDiskAccess
              ? current
              : {
                  ...current,
                  capabilities: sameCapabilities ? current.capabilities : refreshed.capabilities,
                  ...nextPermissions,
                };
          }
          const next = keepPermissions
            ? { ...refreshed, accessibility: current.accessibility, screenRecording: current.screenRecording, fullDiskAccess: current.fullDiskAccess }
            : refreshed;
          return sameRefreshedSnapshot(current, next) ? current : { ...current, capabilities: next.capabilities, launchAtLogin: next.launchAtLogin, showInMenuBar: next.showInMenuBar, menuBarIcon: next.menuBarIcon ?? (next.showInMenuBar ? 'default' : 'hidden'), showRecentCopyInMenuBar: next.showRecentCopyInMenuBar, onboardingCompleted: next.onboardingCompleted, shortcutsDisabled: next.shortcutsDisabled, appearance: next.appearance, theme: next.theme, wallpapers: next.wallpapers ?? [], activeWallpaperId: next.activeWallpaperId ?? null, windowOpacity: normalizeWindowOpacity(next.windowOpacity), windowPositionMode: next.windowPositionMode, accessibility: next.accessibility, screenRecording: next.screenRecording, fullDiskAccess: next.fullDiskAccess, shortcutErrors: next.shortcutErrors, locale: next.locale, translationEngine: next.translationEngine, translationPreferences: next.translationPreferences, storageError: next.storageError, clipboardCaptureEnabled: next.clipboardCaptureEnabled };
        });
      }
    } catch (err) {
      if (targetRef.current === 'settings') throw err;
      if (!silent) setError(true);
    } finally {
      if (refreshesSnapshot && !silent) setPending((count) => count - 1);
    }
  }, []);

  const windowKeyDown = useEffectEvent((event: KeyboardEvent) => {
    const windowVisible = target === 'translation'
      ? snapshot.window.standaloneTranslationVisible
      : snapshot.window.clipboardVisible;
    if (windowVisible && matchesBinding({ code: 'KeyW', modifiers: [snapshot.capabilities.primaryModifier] }, event)) {
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    if (snapshot.shortcutsDisabled) return;
    const preferences = snapshot.translationPreferences;
    if (!translationShortcutEnabled(preferences, 'openSettings') || event.defaultPrevented || event.isComposing || event.keyCode === 229 || editsText(event)
      || !matchesBinding(preferences.shortcuts.openSettings, event)) return;
    event.preventDefault();
    if (!event.repeat) void command('window_show', { target: 'settings' });
  });
  useEffect(() => {
    if (!connected || target === 'settings') return;
    const keydown = (event: KeyboardEvent) => windowKeyDown(event);
    window.addEventListener('keydown', keydown, true);
    return () => window.removeEventListener('keydown', keydown, true);
  }, [connected, target]);

  useEffect(() => {
    if (!native || snapshot.capabilities.platform !== 'windows') return;
    const suppressDefaultContextMenu = (event: MouseEvent) => {
      if (event.defaultPrevented) return;
      const targetEl = event.target instanceof HTMLElement ? event.target : null;
      if (targetEl?.closest('input, textarea, [contenteditable="true"]')) return;
      if (window.getSelection()?.toString()) return;
      event.preventDefault();
    };
    window.addEventListener('contextmenu', suppressDefaultContextMenu);
    return () => window.removeEventListener('contextmenu', suppressDefaultContextMenu);
  }, [snapshot.capabilities.platform]);

  async function openStorageDataDir() {
    if (!native) return;
    setStorageActionError(null);
    try { await invoke('storage_open_data_dir'); }
    catch { setStorageActionError('openDir'); }
  }

  async function handleStorageResetClick() {
    if (!native || resettingStorage) return;
    if (!confirmStorageReset) {
      setConfirmStorageReset(true);
      setStorageActionError(null);
      return;
    }
    setResettingStorage(true);
    setStorageActionError(null);
    try {
      await invoke('storage_backup_and_reset');
      setConfirmStorageReset(false);
    } catch {
      setStorageActionError('reset');
    } finally {
      setResettingStorage(false);
    }
  }

  const activity = useCallback((delta: 1 | -1) => { setPending((count) => Math.max(0, count + delta)); }, []);
  const suppressActivityBeam = useCallback((delta: 1 | -1) => { setBeamSuppressed((count) => Math.max(0, count + delta)); }, []);
  const common = { t, snapshot, command, native, activity, suppressActivityBeam };
  return <>
    {!native && <nav className="preview-bar" aria-label={t('preview')}>
      <span className="preview-brand"><Waves /><strong>Nami</strong><span>{t('preview')}</span></span>
      <div className="preview-navigation">{(['translation', 'clipboard', 'settings'] as const).map((name) => <button key={name} aria-pressed={target === name} onClick={() => setTarget(name)}>{t(name)}</button>)}</div>
    </nav>}
    {snapshot.storageError && <div role="alert" className="global-error">
      <span className="global-error-text">
        {storageActionError === 'reset'
          ? t('storageBackupResetFailed')
          : storageActionError === 'openDir'
            ? t('storageOpenDataDirFailed')
            : t('historyStorageError')}
      </span>
      {native && <div className="global-error-actions">
        {snapshot.capabilities.clipboardOpenTarget && !confirmStorageReset && (
          <button
            type="button"
            className="global-error-btn"
            disabled={resettingStorage}
            onClick={() => void openStorageDataDir()}
          >
            {t('storageOpenDataDirAction')}
          </button>
        )}
        {confirmStorageReset && !resettingStorage && (
          <button
            type="button"
            className="global-error-btn"
            onClick={() => setConfirmStorageReset(false)}
          >
            {t('clipboardCancel')}
          </button>
        )}
        <button
          type="button"
          className={cn('global-error-btn', confirmStorageReset && 'global-error-btn-danger')}
          disabled={resettingStorage}
          onClick={() => void handleStorageResetClick()}
        >
          {resettingStorage
            ? t('storageBackupResetRunning')
            : confirmStorageReset
              ? t('storageBackupResetConfirm')
              : t('storageBackupResetAction')}
        </button>
      </div>}
    </div>}
    {error && <div role="alert" className="global-error">
      <span>{t('nativeError')}</span>
      {connected
        ? <button type="button" onClick={() => setError(false)}>{t('dismiss')}</button>
        : <button type="button" onClick={() => { setError(false); setConnectAttempt((value) => value + 1); }}>{t('retry')}</button>}
    </div>}
    <main className={cn('app-surface', target)} data-connected={connected || undefined}>
      <ActivityBeam label={t('working')} active={((!connected && !error) || pending > 0) && beamSuppressed === 0} />
      <Suspense fallback={null}>
        {connected && target === 'translation' && <Translation {...common} />}
        {connected && target === 'clipboard-detail' && <ClipboardDetailHost {...common} />}
        {connected && target === 'clipboard' && (snapshot.capabilities.nativeHistory ? <RecordsWorkspace {...common} /> : <ClipboardHost {...common} />)}
        {connected && target === 'settings' && <Settings {...common} />}
      </Suspense>
    </main>
  </>;
}

export interface ViewProps {
  t: ReturnType<typeof translator>;
  snapshot: AppSnapshot;
  command: (name: string, args?: Record<string, unknown>) => Promise<void>;
  native: boolean;
  activity: ActivityTracker;
  suppressActivityBeam?: ActivityTracker;
}
