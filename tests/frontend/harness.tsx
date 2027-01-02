import { act, cleanup, render, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, vi } from 'vitest';
import { initialSnapshot, type AppSnapshot, type SettingsSectionResetParams, type SmartViewsPatch, type TranslationOutput, type TranslationPreferences, type TranslationScope, type WindowState } from '../../src/shared/contracts';
import { resolveSmartViews } from '../../src/shared/smartViews';
import { defaultClipboardSearch } from '../../src/shared/clipboardSearch';
import { clipboardOnlyActions, customizableClipboardRecordActions, defaultClipboardShortcuts, normalizeClipboardLeftClickAction, normalizeClipboardMiddleClickAction, sameClipboardBinding, sharedRecordActions, type ClipboardLeftClickAction, type ClipboardMiddleClickAction, type ClipboardRecordAction } from '../../src/shared/clipboardShortcuts';
import { defaultClipboardBinding, defaultTranslationShortcuts, generalShortcutActions, globalTranslationActions, normalizeBinding, recordWindowActions, shortcutError, type KeyBinding, type ShortcutAction, type TranslationShortcuts } from '../../src/shared/shortcuts';
import { resetWindowMoveGuard } from '../../src/shared/windowMoveGuard';
import { clearDetailLinkPreviewCache, resetFaviconSessionCache } from '../../src/clipboard/linkPreview';
import { clearDetailPaletteCache } from '../../src/clipboard/useDetailRecordCaches';
import { resetRuntimeProviderLanguages } from '../../src/shared/languages';

const bridge = vi.hoisted(() => ({
  label: 'translation',
  snapshot: undefined as unknown as AppSnapshot,
  translationOutputs: { standalone: null as TranslationOutput | null, clipboard: null as TranslationOutput | null },
  detailModes: new Map<string, 'translate'>(),
  themeOpacities: new Map<string, number>(),
  stagedWallpaper: null as { token: string; name: string; width: number; height: number; previewDataUrl: string } | null,
  lastCommittedCrop: null as { x: number; y: number; width: number; height: number } | null,
  listeners: new Map<string, Set<(event: { payload: unknown }) => void>>(),
  invoke: vi.fn(),
  listen: vi.fn(),
  moved: vi.fn(),
  resized: vi.fn(),
  close: vi.fn(),
}));

export { bridge };

vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true, invoke: bridge.invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen: bridge.listen }));
vi.mock('@tauri-apps/api/webview', () => ({ getCurrentWebview: () => ({ label: bridge.label }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'translation', onMoved: bridge.moved, onResized: bridge.resized, close: bridge.close }) }));

import App from '../../src/App';

const frames = new Map<number, FrameRequestCallback>();
let nextFrame = 0;

function rightExtentFor(window: WindowState) {
  if (!window.clipboardVisible) return 0;
  return window.clipboardDetailVisible ? window.clipboardDetailWidth : 0;
}

export const scrollTo = vi.fn(function (this: HTMLElement, first?: number | ScrollToOptions, second?: number) {
  this.scrollTop = typeof first === 'number' ? second ?? 0 : first?.top ?? this.scrollTop;
});
export const scrollIntoView = vi.fn();
export const setPointerCapture = vi.fn();
export const releasePointerCapture = vi.fn();
export let reducedMotion = false;

beforeAll(() => {
  if (!HTMLDialogElement.prototype.showModal) {
    Object.defineProperties(HTMLDialogElement.prototype, {
      showModal: { configurable: true, value(this: HTMLDialogElement) { this.open = true; } },
      close: { configurable: true, value(this: HTMLDialogElement) { this.open = false; } },
    });
  }
  window.scrollTo = vi.fn();
  Object.defineProperty(document, 'fonts', { configurable: true, value: { ready: Promise.resolve() } });
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => ({
    font: '', measureText: (text: string) => ({ width: text.length * 6 }),
  }) as unknown as CanvasRenderingContext2D);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: reducedMotion && query.includes('prefers-reduced-motion'), media: query, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => { frames.set(++nextFrame, callback); return nextFrame; });
  vi.stubGlobal('cancelAnimationFrame', (id: number) => frames.delete(id));
  if (!globalThis.PointerEvent) vi.stubGlobal('PointerEvent', class extends MouseEvent {
    readonly pointerId: number;
    constructor(type: string, options: PointerEventInit = {}) { super(type, options); this.pointerId = options.pointerId ?? 0; }
  });
  HTMLElement.prototype.scrollTo = scrollTo;
  HTMLElement.prototype.scrollIntoView = scrollIntoView;
  HTMLElement.prototype.setPointerCapture = setPointerCapture;
  HTMLElement.prototype.releasePointerCapture = releasePointerCapture;
});

beforeEach(() => {
  cleanup();
  resetWindowMoveGuard();
  resetRuntimeProviderLanguages();
  delete document.documentElement.dataset.appearance;
  delete document.documentElement.dataset.theme;
  delete document.documentElement.dataset.hasWallpaper;
  document.documentElement.style.removeProperty('--wallpaper-image');
  bridge.label = 'translation';
  bridge.themeOpacities.clear();
  bridge.stagedWallpaper = null;
  bridge.lastCommittedCrop = null;
  bridge.snapshot = structuredClone(initialSnapshot);
  bridge.snapshot.clipboardControls.shortcuts = defaultClipboardShortcuts('meta');
  bridge.snapshot.capabilities = { platform: 'macos', nativeHistory: true, nativeChrome: true, nativeMaterial: true, selection: true, imageOcr: true, screenshotTranslation: true, appleTranslation: false, clipboardWrite: true, autoPaste: true, clipboardOpenTarget: true, clipboardDrag: true, launchAtLogin: true, menuBarToggle: true, accessibilityPermission: true, screenRecordingPermission: true, fullDiskAccessPermission: true, primaryModifier: 'meta' };
  bridge.snapshot.translationEngine = 'edge';
  bridge.snapshot.translationPreferences = { engine: 'edge', autoFallback: true, sourceLanguage: 'auto', primaryLanguage: 'en', secondaryLanguage: 'zh-CN', quickTranslateEnabled: true, screenshotTranslateEnabled: true, autofillSelectedText: true, disabledShortcuts: [], shortcuts: defaultTranslationShortcuts('meta') };
  bridge.translationOutputs = { standalone: null, clipboard: null };
  bridge.detailModes.clear();
  bridge.snapshot.window.standaloneTranslationVisible = true;
  bridge.snapshot.window.clipboardVisible = false;
  bridge.snapshot.window.clipboardDetailVisible = false;
  bridge.snapshot.window.clipboardDetailTranslate = false;
  bridge.snapshot.window.clipboardExtent = 0;
  bridge.snapshot.window.rightExtent = 0;
  bridge.listeners.clear(); frames.clear(); reducedMotion = false;
  bridge.invoke.mockReset().mockImplementation(async (name: string, args?: unknown) => {
    if (name === 'selection_take' || name === 'clipboard_translation_take') return null;
    if (name === 'translation_cancel') return undefined;
    if (name === 'translation_run') {
      const request = args as { text: string; source: string; targets: string[]; scope?: TranslationScope; reuseTargetIndex?: number };
      const scope: TranslationScope = request.scope ?? 'standalone';
      const previous = bridge.translationOutputs[scope];
      const count = bridge.invoke.mock.calls.filter(([cmd]) => cmd === 'translation_run').length;
      const output: TranslationOutput = {
        id: count === 1 ? 'translation-test' : `translation-test-${count}`,
        text: request.text,
        sourceLanguage: request.source,
        translation: { requestedSource: request.source, engine: bridge.snapshot.translationEngine, strategyVersion: 1, detections: [] },
        targetLanguages: request.targets,
        translations: request.targets.map((target, index) => request.reuseTargetIndex !== undefined && index !== request.reuseTargetIndex && previous?.text === request.text && previous.translation.requestedSource === request.source && previous.targetLanguages[index] === target ? previous.translations[index] : `Synthetic translation ${index + 1}`),
      };
      bridge.translationOutputs[scope] = output;
      return output;
    }
    if (name === 'translation_copy' || name === 'translation_screenshot_clear' || name === 'translation_screenshot_enlarge' || name === 'translation_screenshot_copy') return undefined;
    if (name === 'translation_screenshot_paste') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_capture_set') {
      bridge.snapshot.clipboardCaptureEnabled = Boolean((args as { enabled: boolean }).enabled);
      deliver('clipboard_capture_changed', bridge.snapshot.clipboardCaptureEnabled);
      return;
    }
    if (name === 'launch_at_login_set') {
      bridge.snapshot.launchAtLogin = Boolean((args as { enabled: boolean }).enabled);
      deliver('launch_at_login_changed', bridge.snapshot.launchAtLogin);
      return bridge.snapshot.launchAtLogin;
    }
    if (name === 'menu_bar_icon_set') {
      const icon = (args as { icon: typeof bridge.snapshot.menuBarIcon }).icon;
      bridge.snapshot.menuBarIcon = icon;
      bridge.snapshot.showInMenuBar = icon !== 'hidden';
      deliver('menu_bar_icon_changed', icon);
      return icon;
    }
    if (name === 'show_recent_copy_in_menu_bar_set') {
      bridge.snapshot.showRecentCopyInMenuBar = Boolean((args as { enabled: boolean }).enabled);
      deliver('show_recent_copy_in_menu_bar_changed', bridge.snapshot.showRecentCopyInMenuBar);
      return bridge.snapshot.showRecentCopyInMenuBar;
    }
    if (name === 'shortcuts_disabled_set') {
      bridge.snapshot.shortcutsDisabled = Boolean((args as { disabled: boolean }).disabled);
      deliver('shortcuts_disabled_changed', bridge.snapshot.shortcutsDisabled);
      return bridge.snapshot.shortcutsDisabled;
    }
    if (name === 'appearance_set') {
      const mode = (args as { mode: typeof bridge.snapshot.appearance }).mode;
      bridge.snapshot.appearance = mode;
      deliver('appearance_changed', mode);
      return;
    }
    if (name === 'theme_set') {
      const theme = (args as { theme: typeof bridge.snapshot.theme }).theme;
      bridge.snapshot.theme = theme;
      bridge.snapshot.activeWallpaperId = null;
      const nextOpacity = bridge.themeOpacities.get(theme) ?? 72;
      bridge.snapshot.windowOpacity = nextOpacity;
      deliver('theme_changed', theme);
      deliver('window_opacity_changed', nextOpacity);
      deliver('wallpaper_state_changed', { wallpapers: bridge.snapshot.wallpapers, activeWallpaperId: null });
      return;
    }
    if (name === 'window_opacity_preview') {
      return undefined;
    }
    if (name === 'window_opacity_set') {
      const opacity = Number((args as { opacity: number }).opacity);
      bridge.snapshot.windowOpacity = opacity;
      if (bridge.snapshot.activeWallpaperId) {
        bridge.snapshot.wallpapers = bridge.snapshot.wallpapers.map((item) => (
          item.id === bridge.snapshot.activeWallpaperId ? { ...item, opacity } : item
        ));
        deliver('wallpaper_state_changed', {
          wallpapers: bridge.snapshot.wallpapers,
          activeWallpaperId: bridge.snapshot.activeWallpaperId,
        });
      } else {
        bridge.themeOpacities.set(bridge.snapshot.theme, opacity);
      }
      deliver('window_opacity_changed', opacity);
      return;
    }
    if (name === 'wallpaper_pick' || name === 'wallpaper_stage_path') {
      const staged = {
        token: 'wp-token-1',
        name: 'alpine-dusk',
        width: 1920,
        height: 1080,
        previewDataUrl: 'data:image/jpeg;base64,/9j/4AAQSkZJRg==',
      };
      bridge.stagedWallpaper = staged;
      return staged;
    }
    if (name === 'wallpaper_stage_clear') {
      bridge.stagedWallpaper = null;
      return undefined;
    }
    if (name === 'wallpaper_drop_active_set') {
      return undefined;
    }
    if (name === 'wallpaper_commit') {
      const { token, crop } = args as {
        token: string;
        crop?: { x: number; y: number; width: number; height: number };
      };
      const staged = bridge.stagedWallpaper;
      if (!staged || staged.token !== token) throw new Error('wallpaper_stage_missing');
      bridge.stagedWallpaper = null;
      bridge.lastCommittedCrop = crop ?? null;
      const item = {
        id: `wp-${bridge.snapshot.wallpapers.length + 1}`,
        name: staged.name,
        width: 1120,
        height: 760,
        opacity: 45,
        createdAt: Date.now(),
        thumbUrl: `nami-media://localhost/wallpaper/wp-${bridge.snapshot.wallpapers.length + 1}/thumb`,
        imageUrl: `nami-media://localhost/wallpaper/wp-${bridge.snapshot.wallpapers.length + 1}/image`,
      };
      bridge.snapshot.wallpapers = [...bridge.snapshot.wallpapers, item];
      bridge.snapshot.activeWallpaperId = item.id;
      bridge.snapshot.windowOpacity = 45;
      deliver('window_opacity_changed', 45);
      deliver('wallpaper_state_changed', {
        wallpapers: bridge.snapshot.wallpapers,
        activeWallpaperId: item.id,
      });
      return item;
    }
    if (name === 'wallpaper_select') {
      const id = (args as { id: string }).id;
      const found = bridge.snapshot.wallpapers.find((item) => item.id === id);
      if (!found) throw new Error('not_found');
      bridge.snapshot.activeWallpaperId = id;
      bridge.snapshot.windowOpacity = found.opacity;
      deliver('window_opacity_changed', found.opacity);
      deliver('wallpaper_state_changed', {
        wallpapers: bridge.snapshot.wallpapers,
        activeWallpaperId: id,
      });
      return undefined;
    }
    if (name === 'wallpaper_delete') {
      const id = (args as { id: string }).id;
      const removedIndex = bridge.snapshot.wallpapers.findIndex((item) => item.id === id);
      const wasActive = bridge.snapshot.activeWallpaperId === id;
      bridge.snapshot.wallpapers = bridge.snapshot.wallpapers.filter((item) => item.id !== id);
      if (wasActive) {
        if (bridge.snapshot.wallpapers.length > 0 && removedIndex >= 0) {
          const fallbackIndex = Math.min(Math.max(0, removedIndex - 1), bridge.snapshot.wallpapers.length - 1);
          const nextWallpaper = bridge.snapshot.wallpapers[fallbackIndex];
          bridge.snapshot.activeWallpaperId = nextWallpaper.id;
          bridge.snapshot.windowOpacity = nextWallpaper.opacity;
          deliver('window_opacity_changed', nextWallpaper.opacity);
        } else {
          const fallbackOpacity = bridge.themeOpacities.get('lunar') ?? 72;
          bridge.snapshot.theme = 'lunar';
          bridge.snapshot.activeWallpaperId = null;
          bridge.snapshot.windowOpacity = fallbackOpacity;
          deliver('theme_changed', 'lunar');
          deliver('window_opacity_changed', fallbackOpacity);
        }
      }
      deliver('wallpaper_state_changed', {
        wallpapers: bridge.snapshot.wallpapers,
        activeWallpaperId: bridge.snapshot.activeWallpaperId,
      });
      return undefined;
    }
    if (name === 'window_position_mode_set') {
      const mode = (args as { mode: typeof bridge.snapshot.windowPositionMode }).mode;
      bridge.snapshot.windowPositionMode = mode;
      deliver('window_position_mode_changed', mode);
      return;
    }
    if (name === 'records_image_height_set') {
      const height = Number((args as { height: number }).height);
      bridge.snapshot.clipboardControls = { ...bridge.snapshot.clipboardControls, imageHeight: height };
      deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      return;
    }
    if (name === 'clipboard_details_select') {
      const browsing = (args as { browsing?: boolean }).browsing;
      if (browsing !== undefined) bridge.snapshot.window.recordsBrowsing = browsing;
      else if (bridge.snapshot.window.recordsBrowsing === false) return;
      const nextId = (args as { recordId: string | null }).recordId;
      if (bridge.snapshot.window.clipboardDetailId !== nextId) {
        bridge.snapshot.window.clipboardDetailId = nextId;
        bridge.detailModes.clear();
        bridge.snapshot.window.clipboardDetailTranslate = false;
        bridge.snapshot.window.clipboardDetailDerived = false;
      }
      deliver('window_state', structuredClone(bridge.snapshot.window));
    }
    if (name === 'clipboard_detail_derived_set') {
      const state = bridge.snapshot.window;
      const active = Boolean((args as { active?: boolean } | undefined)?.active)
        && state.clipboardVisible
        && state.clipboardDetailVisible
        && !state.clipboardDetailTranslate
        && state.clipboardDetailId !== null;
      if (Boolean(state.clipboardDetailDerived) !== active) {
        state.clipboardDetailDerived = active;
        deliver('window_state', structuredClone(state));
        return true;
      }
      return false;
    }
    if (name === 'clipboard_detail_action_trigger') {
      const action = (args as { action?: string } | undefined)?.action;
      if (action !== 'copy' && action !== 'paste' && action !== 'pageUp' && action !== 'pageDown') return false;
      const state = bridge.snapshot.window;
      if (!state.clipboardVisible || !state.clipboardDetailVisible || state.recordsEditorOpen) return false;
      deliver('clipboard_detail_action', action);
      return true;
    }
    if (name === 'clipboard_feedback_emit') {
      const kind = (args as { kind?: string } | undefined)?.kind;
      if (kind) deliver('clipboard_feedback', kind);
      return;
    }
    if (name === 'clipboard_detail_mode_exit') {
      const state = bridge.snapshot.window;
      if (state.recordsEditorOpen) return false;
      const hadMode = Boolean(state.clipboardDetailVisible && state.clipboardDetailTranslate);
      if (!hadMode) return false;
      if (state.clipboardDetailId) bridge.detailModes.delete(state.clipboardDetailId);
      state.clipboardDetailTranslate = false;
      deliver('window_state', structuredClone(state));
      return true;
    }
    if (name === 'clipboard_detail_mode_forget') {
      const ids = ((args as { recordIds?: string[] } | undefined)?.recordIds ?? []);
      const state = bridge.snapshot.window;
      let changed = false;
      for (const id of ids) {
        if (bridge.detailModes.get(id) === 'translate') {
          bridge.detailModes.delete(id);
          if (state.clipboardDetailId === id && state.clipboardDetailTranslate) {
            state.clipboardDetailTranslate = false;
            changed = true;
          }
        }
      }
      if (changed) deliver('window_state', structuredClone(state));
      return;
    }
    if (name === 'records_editor_escape') {
      if (!bridge.snapshot.window.recordsEditorOpen) return false;
      deliver('records_escape_requested', undefined);
      return true;
    }
    if (name === 'records_editor_set' && (args as { open?: boolean }).open !== undefined) {
      bridge.snapshot.window.recordsEditorOpen = (args as { open: boolean }).open;
      deliver('window_state', structuredClone(bridge.snapshot.window));
    }
    if (name === 'clipboard_key_forward') {
      const event = (args as { event?: unknown } | undefined)?.event;
      if (event) deliver('clipboard_key_forwarded', event);
      return;
    }
    if (name === 'clipboard_note_open') deliver('clipboard_note_requested', (args as { recordId: string }).recordId);
    if (name === 'records_details_toggle') {
      const { recordId, returnFocus } = (args ?? {}) as { recordId?: string; returnFocus?: boolean };
      const state = bridge.snapshot.window;
      state.recordsBrowsing = true;
      state.clipboardVisible = true;
      const nextVisible = !state.clipboardDetailVisible || Boolean(recordId && state.clipboardDetailId !== recordId);
      const changedRecord = Boolean(recordId && state.clipboardDetailId !== recordId);
      state.clipboardDetailVisible = nextVisible;
      if (recordId) state.clipboardDetailId = recordId;
      if (!nextVisible || changedRecord) {
        bridge.detailModes.clear();
        state.clipboardDetailTranslate = false;
        state.clipboardDetailDerived = false;
      }
      state.clipboardExtent = state.clipboardWidth;
      state.rightExtent = rightExtentFor(state);
      deliver('window_state', structuredClone(state));
      if (returnFocus && !state.clipboardDetailVisible) deliver('clipboard_focus_requested', state.clipboardDetailId ?? null);
    }
    if (name === 'clipboard_text_paste') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_file_text_copy') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_file_text_paste') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_data_image_copy') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'clipboard_data_image_paste') return { status: 'dispatched', copyStatus: 'current', code: null };
    if (name === 'window_start_drag') return undefined;
    if (name === 'clipboard_width_set') return undefined;
    if (name === 'settings_ready') return undefined;
    if (name === 'settings_resize_height') return undefined;
    if (name === 'clipboard_ready' || name === 'clipboard_detail_ready') return undefined;
    if (name === 'settings_close_complete') return undefined;
    if (name === 'translation_preferences_set') {
      const patch = args as Partial<TranslationPreferences>;
      const current = bridge.snapshot.translationPreferences;
      const swapped: Partial<TranslationPreferences> = {};
      if (patch.primaryLanguage && !patch.secondaryLanguage && patch.primaryLanguage === current.secondaryLanguage) {
        swapped.secondaryLanguage = current.primaryLanguage;
      } else if (patch.secondaryLanguage && !patch.primaryLanguage && patch.secondaryLanguage === current.primaryLanguage) {
        swapped.primaryLanguage = current.secondaryLanguage;
      }
      const next = { ...current, ...patch, ...swapped };
      bridge.snapshot.translationPreferences = next;
      bridge.snapshot.translationEngine = next.engine;
      deliver('translation_preferences_changed', structuredClone(next));
      deliver('translation_engine_changed', next.engine);
      return;
    }
    if (name === 'translation_shortcut_set') {
      const { action, binding, enabled } = args as { action: ShortcutAction; binding: TranslationShortcuts[ShortcutAction]; enabled?: boolean };
      if (action !== 'openTranslation' && action !== 'screenshotTranslation') throw new Error('invalid_argument');
      const preferences = bridge.snapshot.translationPreferences;
      const candidate = enabled === true ? preferences.shortcuts[action] : binding;
      if (candidate && Object.entries(bridge.snapshot.clipboardControls.shortcuts).some(([recordAction, shortcut]) =>
        (generalShortcutActions.some((entry) => entry === action) || sharedRecordActions.some((entry) => entry === recordAction))
        && shortcut.binding && sameClipboardBinding(shortcut.binding, candidate))) throw new Error('shortcut_clipboard_panel');
      if (enabled !== undefined) {
        if (action === 'openTranslation') preferences.quickTranslateEnabled = enabled;
        else preferences.screenshotTranslateEnabled = enabled;
      } else {
        const error = shortcutError(action, binding, preferences.shortcuts, bridge.snapshot.clipboardBinding);
        if (error) throw new Error(error);
        preferences.shortcuts = { ...preferences.shortcuts, [action]: binding ? normalizeBinding(binding) : null };
      }
      deliver('translation_preferences_changed', structuredClone(bridge.snapshot.translationPreferences));
      return;
    }
    if (name === 'translation_shortcuts_restore') {
      const { general, group } = (args as { general?: boolean; group?: 'global' | 'window' | 'records' } | undefined) ?? {};
      const preferences = bridge.snapshot.translationPreferences;
      const primary = bridge.snapshot.capabilities.primaryModifier;
      const defaults = defaultTranslationShortcuts(primary);
      const recordDefaults = defaultClipboardShortcuts(primary);
      if (group === 'global') {
        bridge.snapshot.clipboardBinding = defaultClipboardBinding;
        bridge.snapshot.clipboardShortcutEnabled = true;
        for (const action of globalTranslationActions) preferences.shortcuts[action] = defaults[action];
        preferences.disabledShortcuts = preferences.disabledShortcuts.filter((action) => !globalTranslationActions.some((entry) => entry === action));
        deliver('translation_preferences_changed', structuredClone(bridge.snapshot.translationPreferences));
        deliver('clipboard_binding_changed', { binding: bridge.snapshot.clipboardBinding, enabled: bridge.snapshot.clipboardShortcutEnabled, shortcutErrors: bridge.snapshot.shortcutErrors });
        return;
      }
      if (group === 'window') {
        for (const action of recordWindowActions) preferences.shortcuts[action] = defaults[action];
        preferences.disabledShortcuts = preferences.disabledShortcuts.filter((action) => !recordWindowActions.some((entry) => entry === action));
        deliver('translation_preferences_changed', structuredClone(bridge.snapshot.translationPreferences));
        return;
      }
      if (group === 'records') {
        Object.assign(bridge.snapshot.clipboardControls.shortcuts, recordDefaults);
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
        return;
      }
      const actions: readonly ShortcutAction[] = general ? recordWindowActions : globalTranslationActions;
      for (const action of actions) preferences.shortcuts[action] = defaults[action];
      preferences.disabledShortcuts = preferences.disabledShortcuts.filter((action) => !actions.includes(action));
      if (general) {
        for (const action of sharedRecordActions) bridge.snapshot.clipboardControls.shortcuts[action] = recordDefaults[action];
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      }
      deliver('translation_preferences_changed', structuredClone(bridge.snapshot.translationPreferences));
      return;
    }
    if (name === 'clipboard_recording_type_set') {
      const { kind, enabled } = args as { kind: keyof AppSnapshot['clipboardRecordingTypes']; enabled: boolean };
      bridge.snapshot.clipboardRecordingTypes = { ...bridge.snapshot.clipboardRecordingTypes, [kind]: enabled };
      deliver('clipboard_recording_types_changed', structuredClone(bridge.snapshot.clipboardRecordingTypes));
      return structuredClone(bridge.snapshot.clipboardRecordingTypes);
    }
    if (name === 'clipboard_record_shortcut_set') {
      const { action, enabled, binding } = args as { action: ClipboardRecordAction; enabled?: boolean; binding?: KeyBinding | null };
      if (!customizableClipboardRecordActions.some((entry) => entry === action)) throw new Error('invalid_argument');
      const shortcuts = bridge.snapshot.clipboardControls.shortcuts;
      const candidate = enabled === true ? shortcuts[action].binding : binding;
      const primary = bridge.snapshot.capabilities.primaryModifier;
      if (candidate && (
        (candidate.code === 'KeyC' && candidate.modifiers.length === 1 && candidate.modifiers[0] === primary)
        || (candidate.modifiers.length === 0 && ['Escape', 'Tab', 'Enter', 'Space', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(candidate.code))
      )) throw new Error('shortcut_reserved_fixed');
      const reserved = generalShortcutActions;
      if (candidate && [...Object.entries(shortcuts).flatMap(([key, shortcut]) => key === action ? [] : [shortcut.binding]), bridge.snapshot.clipboardBinding, ...reserved.map((entry) => bridge.snapshot.translationPreferences.shortcuts[entry])]
        .some((current) => current && sameClipboardBinding(current, candidate))) throw new Error('shortcut_clipboard_panel');
      if (enabled !== undefined) shortcuts[action].enabled = enabled;
      else shortcuts[action].binding = binding ?? null;
      deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      return;
    }
    if (name === 'records_preview_lines_set') {
      const { lines } = args as { lines: number };
      bridge.snapshot.clipboardControls.previewLines = { clipboard: lines };
      deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      return;
    }
    if (name === 'records_open_focus_set') {
      bridge.snapshot.clipboardControls.recordsOpenFocus = (args as { focus: 'search' | 'list' }).focus;
      deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      return;
    }
    if (name === 'clipboard_behavior_set') {
      const {
        hoverPreviewEnabled,
        hoverPreviewDelayMs,
        leftClickAction,
        middleClickAction,
        keepSearchOnHide,
        keepFilterOnHide,
        showInvisibleCharacters,
      } = args as {
        hoverPreviewEnabled?: boolean;
        hoverPreviewDelayMs?: number;
        leftClickAction?: ClipboardLeftClickAction;
        middleClickAction?: ClipboardMiddleClickAction;
        keepSearchOnHide?: boolean;
        keepFilterOnHide?: boolean;
        showInvisibleCharacters?: boolean;
      };
      let changed = false;
      if (hoverPreviewEnabled !== undefined) {
        bridge.snapshot.clipboardControls.hoverPreviewEnabled = hoverPreviewEnabled;
        changed = true;
      }
      if (hoverPreviewDelayMs !== undefined) {
        bridge.snapshot.clipboardControls.hoverPreviewDelayMs = hoverPreviewDelayMs;
        changed = true;
      }
      if (leftClickAction !== undefined) {
        const normalized = normalizeClipboardLeftClickAction(leftClickAction);
        bridge.snapshot.clipboardControls.leftClickAction = normalized;
        if (normalized === 'toggleDetail') {
          bridge.snapshot.clipboardControls.hoverPreviewEnabled = false;
        }
        changed = true;
      }
      if (middleClickAction !== undefined) {
        const normalized = normalizeClipboardMiddleClickAction(middleClickAction);
        bridge.snapshot.clipboardControls.middleClickAction = normalized;
        if (normalized === 'toggleDetail') {
          bridge.snapshot.clipboardControls.hoverPreviewEnabled = false;
        }
        changed = true;
      }
      if (keepSearchOnHide !== undefined) {
        bridge.snapshot.clipboardControls.keepSearchOnHide = keepSearchOnHide;
        changed = true;
      }
      if (keepFilterOnHide !== undefined) {
        bridge.snapshot.clipboardControls.keepFilterOnHide = keepFilterOnHide;
        changed = true;
      }
      if (showInvisibleCharacters !== undefined) {
        bridge.snapshot.clipboardControls.showInvisibleCharacters = showInvisibleCharacters;
        changed = true;
      }
      if (changed) {
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      }
      return;
    }
    if (name === 'clipboard_link_preview_set') {
      const { enabled } = args as { enabled: boolean };
      bridge.snapshot.clipboardControls.linkPreviewEnabled = enabled;
      deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      return;
    }
    if (name === 'clipboard_smart_views_set') {
      const { patch } = args as { patch: SmartViewsPatch };
      const current = resolveSmartViews(bridge.snapshot.clipboardControls.smartViews);
      const next = resolveSmartViews({ ...current, ...patch });
      bridge.snapshot.clipboardControls = { ...bridge.snapshot.clipboardControls, smartViews: next };
      deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      return next;
    }
    if (name === 'clipboard_link_favicons_prefetch') return { ready: [], missing: [] };
    if (name === 'clipboard_link_preview_get') return { title: null, imageUrl: null, finalUrl: null, imagePending: false };
    if (name === 'clipboard_link_preview_cancel') return;
    if (name === 'clipboard_shortcut_set') {
      const { binding, enabled, restore } = args as { binding: KeyBinding | null; enabled?: boolean; restore?: boolean };
      if (restore) {
        bridge.snapshot.clipboardBinding = defaultClipboardBinding;
        bridge.snapshot.clipboardShortcutEnabled = true;
        const defaults = defaultClipboardShortcuts(bridge.snapshot.capabilities.primaryModifier);
        for (const action of clipboardOnlyActions) bridge.snapshot.clipboardControls.shortcuts[action] = defaults[action];
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
      } else if (enabled !== undefined) bridge.snapshot.clipboardShortcutEnabled = enabled;
      else {
        const error = shortcutError('clipboard', binding, bridge.snapshot.translationPreferences.shortcuts, null);
        if (error) throw new Error(error);
        bridge.snapshot.clipboardBinding = binding ? normalizeBinding(binding) : null;
      }
      deliver('clipboard_binding_changed', { binding: bridge.snapshot.clipboardBinding, enabled: bridge.snapshot.clipboardShortcutEnabled, shortcutErrors: bridge.snapshot.shortcutErrors });
      return bridge.snapshot.clipboardBinding;
    }
    if (name === 'translation_shortcut_capture') return;
    if (name === 'clipboard_excluded_apps_reset') {
      return bridge.snapshot.capabilities.platform === 'macos'
        ? [
          { bundleId: 'com.apple.Passwords', name: 'Passwords' },
          { bundleId: 'com.apple.keychainaccess', name: 'Keychain Access' },
        ]
        : [];
    }
    if (name === 'clipboard_ignored_types_reset') {
      return [
        'Pasteboard generator type',
        'com.agilebits.onepassword',
        'com.typeit4me.clipping',
        'de.petermaurer.TransientPasteboardType',
        'net.antelle.keeweb',
        'com.apple.is-remote-clipboard',
      ];
    }
    if (name === 'settings_section_reset') {
      const { section } = args as SettingsSectionResetParams;
      if (section === 'clipboardPasteActions') {
        bridge.snapshot.clipboardControls = {
          ...bridge.snapshot.clipboardControls,
          leftClickAction: 'clickPaste',
          middleClickAction: 'none',
          promoteOnPaste: true,
        };
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
        return;
      }
      if (section === 'clipboardDisplayPreview') {
        bridge.snapshot.clipboardControls = {
          ...bridge.snapshot.clipboardControls,
          imageHeight: 50,
          hoverPreviewEnabled: true,
          hoverPreviewDelayMs: 1000,
          showInvisibleCharacters: false,
        };
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
        return;
      }
      if (section === 'clipboardWindowSearch') {
        bridge.snapshot.windowPositionMode = 'mouse';
        bridge.snapshot.clipboardControls = {
          ...bridge.snapshot.clipboardControls,
          recordsOpenFocus: 'search',
          search: { mode: 'mixed', body: true, note: true, imageText: true },
          keepSearchOnHide: true,
          keepFilterOnHide: true,
        };
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
        deliver('window_position_mode_changed', 'mouse');
        return;
      }
      if (section === 'storageRetention') {
        bridge.snapshot.clipboardControls = {
          ...bridge.snapshot.clipboardControls,
          clearOnQuit: false,
        };
        deliver('clipboard_controls_changed', structuredClone(bridge.snapshot.clipboardControls));
        return;
      }
      throw new Error('invalid_argument');
    }
    if (
      name === 'settings_open_website'
      || name === 'settings_open_github'
      || name === 'settings_open_privacy'
      || name === 'settings_open_releases'
      || name === 'settings_open_support_email'
    ) {
      if (!bridge.snapshot.capabilities.clipboardOpenTarget) {
        throw new Error('platform_unavailable');
      }
      return undefined;
    }
    if (name === 'app_update_check') {
      return {
        status: 'upToDate',
        currentVersion: '1.0.0',
        latestVersion: '1.0.0',
        releaseNotes: null,
        releaseUrl: 'https://github.com/atheboron/nami/releases/latest',
        canInstall: false,
      };
    }
    if (name === 'app_update_install') {
      return undefined;
    }
    if (name === 'app_snapshot') return structuredClone(bridge.snapshot);
    return undefined;
  });
  bridge.listen.mockReset().mockImplementation(async (name: string, callback: (event: { payload: unknown }) => void) => {
    const listeners = bridge.listeners.get(name) ?? new Set();
    listeners.add(callback); bridge.listeners.set(name, listeners);
    return () => listeners.delete(callback);
  });
  bridge.moved.mockReset().mockResolvedValue(() => {});
  bridge.resized.mockReset().mockResolvedValue(() => {});
  bridge.close.mockReset().mockResolvedValue(undefined);
  scrollTo.mockClear(); scrollIntoView.mockClear(); setPointerCapture.mockClear(); releasePointerCapture.mockClear();
});

afterEach(() => { cleanup(); resetWindowMoveGuard(); resetFaviconSessionCache(false); clearDetailLinkPreviewCache(); clearDetailPaletteCache(); frames.clear(); });

function deliver(name: string, payload: unknown) {
  bridge.listeners.get(name)?.forEach((callback) => callback({ payload }));
}

export async function emit(name: string, payload: unknown) {
  await act(async () => {
    deliver(name, payload);
  });
}

export async function windowState(patch: Partial<WindowState>) {
  if (patch.clipboardVisible === false || patch.recordsSession !== undefined) {
    bridge.detailModes.clear();
  }
  Object.assign(bridge.snapshot.window, patch);
  await emit('window_state', structuredClone(bridge.snapshot.window));
}

export async function mount(label: 'translation' | 'clipboard' | 'clipboard-detail' | 'settings' = 'translation') {
  bridge.label = label;
  if (label === 'clipboard' || label === 'clipboard-detail') {
    bridge.snapshot.window.clipboardVisible = true;
    bridge.snapshot.window.clipboardExtent = bridge.snapshot.window.clipboardWidth;
    bridge.snapshot.window.rightExtent = rightExtentFor(bridge.snapshot.window);
  }
  const callOffset = bridge.invoke.mock.calls.length;
  const result = render(<App />);
  let snapshotPromise: Promise<unknown> | undefined;
  await waitFor(() => {
    const idx = bridge.invoke.mock.calls.findIndex(([name], index) => index >= callOffset && name === 'app_snapshot');
    if (idx < 0) throw new Error('App has not connected to its native snapshot');
    snapshotPromise = bridge.invoke.mock.results[idx]?.value as Promise<unknown> | undefined;
  });
  let snapshotSettled = false;
  if (snapshotPromise) {
    await Promise.race([
      snapshotPromise.then(() => { snapshotSettled = true; }, () => { snapshotSettled = true; }),
      Promise.resolve().then(() => Promise.resolve()),
    ]);
  }
  if (snapshotSettled) {
    await waitFor(() => {
      if (!result.container.querySelector('main[data-connected="true"], .global-error')) {
        throw new Error('App has not finished mounting its view');
      }
    });
    await act(async () => {});
  } else {
    await act(async () => {});
  }
  return result;
}

export function calls(name: string) { return bridge.invoke.mock.calls.filter(([command]) => command === name); }

export async function flushFrames() {
  await act(async () => {
    const pending = [...frames.values()]; frames.clear();
    pending.forEach((callback) => callback(performance.now()));
  });
}

export function preferReducedMotion() { reducedMotion = true; }
