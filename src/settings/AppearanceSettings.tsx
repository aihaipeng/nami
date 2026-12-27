import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Contrast, Minus, Moon, Plus, Sun } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  DEFAULT_WALLPAPER_OPACITY,
  DEFAULT_WINDOW_OPACITY,
  MAX_WALLPAPERS,
  MAX_WINDOW_OPACITY,
  MIN_WINDOW_OPACITY,
  normalizeWindowOpacity,
  type AppearanceMode,
  type MenuBarIcon,
  type ThemeId,
  type WallpaperItem,
} from '../shared/contracts';
import {
  DEFAULT_CLIPBOARD_IMAGE_HEIGHT,
  normalizeClipboardImageHeight,
} from '../shared/clipboardShortcuts';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { useSegmentedGlide } from '../shared/useSegmentedGlide';
import { normalizeThemeId, THEME_PRESETS } from '../themes';
import { registerSettingsFlush } from './autoSave';
import { useClipboardOptions } from './ClipboardOptions';
import { SettingsField, SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { SmartViewsCard } from './SmartViewsSettings';
import { ThemeCardArt, themeCardInkColor } from './ThemeCardArt';
import { WallpaperImportDialog } from './WallpaperImportDialog';

const IMAGE_HEIGHT_PRESETS = [32, 40, 50, 64, 80, 100, 120, 150, 200] as const;

function useResolvedDark(appearance: AppearanceMode | undefined): boolean {
  const [systemDark, setSystemDark] = useState(() => (
    typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia('(prefers-color-scheme: dark)').matches
      : false
  ));

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const media = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (event: MediaQueryListEvent) => setSystemDark(event.matches);
    setSystemDark(media.matches);
    media.addEventListener?.('change', onChange);
    return () => { media.removeEventListener?.('change', onChange); };
  }, []);

  if (appearance === 'dark') return true;
  if (appearance === 'light') return false;
  return systemDark;
}

function nextGalleryIndex(key: string, index: number, count: number): number | null {
  switch (key) {
    case 'ArrowRight':
      return (index + 1) % count;
    case 'ArrowLeft':
      return (index - 1 + count) % count;
    case 'ArrowDown':
      return Math.min(count - 1, index + 4);
    case 'ArrowUp':
      return Math.max(0, index - 4);
    default:
      return null;
  }
}

export function AppearanceSettings({
  t,
  snapshot,
  command,
  native,
  activity,
}: Pick<ViewProps, 't' | 'snapshot' | 'command' | 'native'> & Partial<Pick<ViewProps, 'activity'>>) {
  const id = useId();
  const toast = useSettingsToast();
  const isDark = useResolvedDark(snapshot.appearance);
  const [openHeight, setOpenHeight] = useState(false);
  const [importOpen, setImportOpen] = useState(false);
  const [deletingWallpaper, setDeletingWallpaper] = useState(false);
  const [savingHeight, setSavingHeight] = useState(false);
  const [savingInvisible, setSavingInvisible] = useState(false);
  const [savingMenuBar, setSavingMenuBar] = useState(false);
  const [savingRecentCopyMenuBar, setSavingRecentCopyMenuBar] = useState(false);
  const canManage = native && !snapshot.storageError;
  const storageUnavailable = Boolean(snapshot.storageError);
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');
  const optionsState = useClipboardOptions(canManage, activity);
  const activeTheme = normalizeThemeId(snapshot.theme);
  const wallpapers = snapshot.wallpapers ?? [];
  const activeWallpaperId = snapshot.activeWallpaperId ?? null;
  const activeMenuBarIcon: MenuBarIcon = snapshot.menuBarIcon ?? (snapshot.showInMenuBar ? 'default' : 'hidden');
  const defaultOpacity = activeWallpaperId ? DEFAULT_WALLPAPER_OPACITY : DEFAULT_WINDOW_OPACITY;
  const savedOpacity = normalizeWindowOpacity(snapshot.windowOpacity);
  const savedOpacityRef = useRef(savedOpacity);
  savedOpacityRef.current = savedOpacity;
  const [localOpacity, setLocalOpacity] = useState(savedOpacity);
  const opacityInputRef = useRef<HTMLInputElement>(null);
  const appearanceRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const galleryRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const dirtyOpacityRef = useRef<number | null>(null);
  const previewRafRef = useRef(0);
  const pendingPreviewRef = useRef<number | null>(null);
  const savedImageHeight = normalizeClipboardImageHeight(snapshot.clipboardControls.imageHeight);
  const [localHeight, setLocalHeight] = useState(savedImageHeight);

  useEffect(() => {
    if (dirtyOpacityRef.current === null) setLocalOpacity(savedOpacity);
  }, [savedOpacity]);
  useEffect(() => { setLocalHeight(savedImageHeight); }, [savedImageHeight]);
  useEffect(() => {
    setOpenHeight(false);
  }, [snapshot.locale]);

  const cancelPendingPreview = useCallback(() => {
    if (previewRafRef.current) {
      window.cancelAnimationFrame(previewRafRef.current);
      previewRafRef.current = 0;
    }
    pendingPreviewRef.current = null;
  }, []);

  useEffect(() => cancelPendingPreview, [cancelPendingPreview]);

  const clearPendingOpacity = useCallback(() => {
    cancelPendingPreview();
    dirtyOpacityRef.current = null;
  }, [cancelPendingPreview]);

  const previewOpacity = useCallback((next: number) => {
    setLocalOpacity(next);
    dirtyOpacityRef.current = next;
    if (!native) {
      void command('window_opacity_preview', { opacity: next });
      return;
    }
    if (snapshot.storageError) return;
    pendingPreviewRef.current = next;
    if (previewRafRef.current) return;
    previewRafRef.current = window.requestAnimationFrame(() => {
      previewRafRef.current = 0;
      const pending = pendingPreviewRef.current;
      pendingPreviewRef.current = null;
      if (pending === null) return;
      void invoke('window_opacity_preview', { opacity: pending }).catch(() => {});
    });
  }, [command, native, snapshot.storageError]);

  const commitOpacity = useCallback(async (targetValue?: number) => {
    const next = targetValue ?? dirtyOpacityRef.current;
    if (next === null) return 'ok' as const;
    cancelPendingPreview();
    dirtyOpacityRef.current = null;
    setLocalOpacity(next);
    if (!native) {
      void command('window_opacity_set', { opacity: next });
      return 'ok' as const;
    }
    if (snapshot.storageError) return 'ok' as const;
    try {
      await invoke('window_opacity_set', { opacity: next });
    } catch {
      const fallback = savedOpacityRef.current;
      setLocalOpacity(fallback);
      void invoke('window_opacity_preview', { opacity: fallback }).catch(() => {});
      toast.error(t('settingsSaveFailed'));
    }
    return 'ok' as const;
  }, [cancelPendingPreview, command, native, snapshot.storageError, t, toast]);

  useEffect(() => {
    const input = opacityInputRef.current;
    if (!input) return;
    const onNativeChange = () => {
      void commitOpacity(normalizeWindowOpacity(Number(input.value)));
    };
    input.addEventListener('change', onNativeChange);
    return () => { input.removeEventListener('change', onNativeChange); };
  }, [commitOpacity, native, snapshot.storageError]);

  useEffect(() => registerSettingsFlush(() => {
    if (dirtyOpacityRef.current === null) return 'ok';
    return commitOpacity();
  }), [commitOpacity]);

  const appearanceOptions = useMemo(() => ([
    { mode: 'light' as const, label: t('appearanceLight'), icon: <Sun aria-hidden="true" /> },
    { mode: 'dark' as const, label: t('appearanceDark'), icon: <Moon aria-hidden="true" /> },
    { mode: 'system' as const, label: t('appearanceSystem'), icon: <Contrast aria-hidden="true" /> },
  ]), [t]);

  const appearanceIndex = Math.max(0, appearanceOptions.findIndex((option) => option.mode === (snapshot.appearance ?? 'system')));
  const appearanceGlide = useSegmentedGlide(appearanceIndex);

  const isWindows = snapshot.capabilities.platform === 'windows';
  const showRecentCopyRow = snapshot.capabilities.menuBarRecentCopy ?? !isWindows;
  const menuBarHeadingText = t(isWindows ? 'settingsSystemTrayHeading' : 'settingsMenuBarHeading');
  const showInMenuBarLabel = t(isWindows ? 'showInSystemTray' : 'showInMenuBar');
  const showInMenuBarFailedText = t(isWindows ? 'showInSystemTrayFailed' : 'showInMenuBarFailed');

  async function saveMenuBarIcon(icon: MenuBarIcon) {
    if (!native || !snapshot.capabilities.menuBarToggle || snapshot.storageError || savingMenuBar) return;
    if (icon === activeMenuBarIcon) return;
    setSavingMenuBar(true);
    try { await invoke('menu_bar_icon_set', { icon }); }
    catch { toast.error(showInMenuBarFailedText); }
    finally { setSavingMenuBar(false); }
  }

  async function saveShowRecentCopyInMenuBar(enabled: boolean) {
    if (!native || !snapshot.capabilities.menuBarToggle || !showRecentCopyRow || snapshot.storageError || !snapshot.showInMenuBar || savingRecentCopyMenuBar) return;
    setSavingRecentCopyMenuBar(true);
    try { await invoke('show_recent_copy_in_menu_bar_set', { enabled }); }
    catch { toast.error(t('showRecentCopyInMenuBarFailed')); }
    finally { setSavingRecentCopyMenuBar(false); }
  }

  function handleRadioArrows(
    event: { key: string; preventDefault: () => void },
    index: number,
    count: number,
    refs: (HTMLButtonElement | null)[],
    onSelect: (nextIndex: number) => void,
  ) {
    if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return;
    event.preventDefault();
    const step = event.key === 'ArrowRight' ? 1 : -1;
    const nextIndex = (index + step + count) % count;
    refs[nextIndex]?.focus({ preventScroll: true });
    onSelect(nextIndex);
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
      checked={snapshot.showInMenuBar}
      aria-disabled={savingMenuBar || undefined}
      onChange={(event) => void saveMenuBarIcon(event.target.checked ? 'default' : 'hidden')}
    />;
  }

  function renderShowRecentCopyInMenuBarControl() {
    if (!native || !snapshot.capabilities.menuBarToggle) {
      return <span className="settings-badge">{t('platformUnavailable')}</span>;
    }
    if (snapshot.storageError) {
      return <span className="settings-badge">{t('storageUnavailable')}</span>;
    }
    return <input
      id="show-recent-copy-in-menu-bar"
      type="checkbox"
      className="settings-checkbox"
      checked={snapshot.showRecentCopyInMenuBar}
      disabled={!snapshot.showInMenuBar}
      aria-disabled={savingRecentCopyMenuBar || undefined}
      onChange={(event) => void saveShowRecentCopyInMenuBar(event.target.checked)}
    />;
  }

  const showInMenuBarInteractive = native && snapshot.capabilities.menuBarToggle && !snapshot.storageError;

  const heightItems = useMemo(() => {
    const defaultTag = t('settingsDefaultTag');
    return IMAGE_HEIGHT_PRESETS.map((px) => ({
      code: String(px),
      name: `${px} px`,
      ...(px === DEFAULT_CLIPBOARD_IMAGE_HEIGHT ? { hint: defaultTag } : {}),
    }));
  }, [t]);

  async function selectImageHeight(code: string) {
    const next = Number(code);
    if (!canManage || !Number.isInteger(next) || next === localHeight || savingHeight) return;
    const previous = localHeight;
    setLocalHeight(next);
    setSavingHeight(true);
    try {
      await invoke('records_image_height_set', { height: next });
    } catch {
      setLocalHeight(previous);
      toast.error(t('clipboardSettingsSaveFailed'));
    } finally {
      setSavingHeight(false);
    }
  }

  const showInvisibleCharacters = Boolean(
    optionsState.options?.showInvisibleCharacters ?? snapshot.clipboardControls.showInvisibleCharacters,
  );

  async function saveInvisibleCharacters(enabled: boolean) {
    if (!canManage || !optionsState.options || savingInvisible) return;
    setSavingInvisible(true);
    try {
      await invoke('clipboard_behavior_set', { showInvisibleCharacters: enabled });
      optionsState.setOptions((previous) => previous && { ...previous, showInvisibleCharacters: enabled });
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
    } finally {
      setSavingInvisible(false);
    }
  }

  function selectBuiltinTheme(next: ThemeId) {
    if (!activeWallpaperId && next === activeTheme) return;
    clearPendingOpacity();
    void command('theme_set', { theme: next });
  }

  async function selectWallpaper(wallpaperId: string) {
    if (activeWallpaperId === wallpaperId) return;
    clearPendingOpacity();
    if (!native) {
      await command('wallpaper_select', { id: wallpaperId });
      return;
    }
    if (snapshot.storageError) return;
    try {
      await invoke('wallpaper_select', { id: wallpaperId });
    } catch {
      toast.error(t('wallpaperSelectFailed'));
    }
  }

  async function deleteSelectedWallpaper() {
    if (!activeWallpaperId || deletingWallpaper) return;
    clearPendingOpacity();
    setDeletingWallpaper(true);
    try {
      if (!native) {
        await command('wallpaper_delete', { id: activeWallpaperId });
        return;
      }
      if (snapshot.storageError) return;
      await invoke('wallpaper_delete', { id: activeWallpaperId });
    } catch {
      toast.error(t('wallpaperDeleteFailed'));
    } finally {
      setDeletingWallpaper(false);
    }
  }

  const handleWallpaperCommitted = useCallback((_item: WallpaperItem) => {
    clearPendingOpacity();
  }, [clearPendingOpacity]);

  const totalCards = THEME_PRESETS.length + wallpapers.length;

  function handleGalleryKeyDown(event: React.KeyboardEvent<HTMLButtonElement>, index: number) {
    const nextIndex = nextGalleryIndex(event.key, index, totalCards);
    if (nextIndex === null) return;
    event.preventDefault();
    galleryRefs.current[nextIndex]?.focus({ preventScroll: true });
    if (nextIndex < THEME_PRESETS.length) {
      selectBuiltinTheme(THEME_PRESETS[nextIndex].id);
    } else {
      const wp = wallpapers[nextIndex - THEME_PRESETS.length];
      if (wp) void selectWallpaper(wp.id);
    }
  }

  return <div className="settings-sections">
    {optionsState.loadError && <SettingsWarningBanner
      role="alert"
      standalone
      message={t('clipboardSettingsLoadFailed')}
      action={<button type="button" className="settings-action" onClick={optionsState.retry}>{t('retry')}</button>}
    />}

    <section aria-labelledby="settings-appearance-heading">
      <div className="settings-section-heading">
        <h2 id="settings-appearance-heading">{t('settingsThemeAppearanceHeading')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="general.appearance">
          <SettingsField label={t('appearance')}>
            {native && snapshot.storageError ? (
              <span className="settings-badge">{t('storageUnavailable')}</span>
            ) : (
              <div
                id="interface-appearance"
                className="settings-segmented settings-appearance-segmented"
                data-sliding="true"
                role="radiogroup"
                aria-label={t('appearance')}
                style={{ '--seg-count': String(appearanceOptions.length), '--seg-index': String(appearanceIndex) } as CSSProperties}
              >
                <span className="settings-segmented-thumb" aria-hidden="true">
                  <span
                    key={appearanceGlide}
                    className={appearanceGlide > 0 ? 'settings-segmented-thumb-body is-gliding' : 'settings-segmented-thumb-body'}
                  />
                </span>
                {appearanceOptions.map((option, index) => {
                  const selected = (snapshot.appearance ?? 'system') === option.mode;
                  return (
                    <button
                      key={option.mode}
                      ref={(node) => { appearanceRefs.current[index] = node; }}
                      type="button"
                      role="radio"
                      className="settings-segmented-btn"
                      data-appearance-mode={option.mode}
                      aria-checked={selected}
                      tabIndex={selected ? 0 : -1}
                      onClick={() => void command('appearance_set', { mode: option.mode })}
                      onKeyDown={(event) => handleRadioArrows(
                        event,
                        index,
                        appearanceOptions.length,
                        appearanceRefs.current,
                        (nextIndex) => { void command('appearance_set', { mode: appearanceOptions[nextIndex].mode }); },
                      )}
                    >
                      {option.icon}
                      <span>{option.label}</span>
                    </button>
                  );
                })}
              </div>
            )}
          </SettingsField>
        </div>

        <div className="settings-search-row" data-setting-key="general.theme">
          <div className="settings-theme-gallery-row">
            <div className="settings-theme-gallery-head">
              <span className="settings-field-content">{t('themePalette')}</span>
              {native && snapshot.storageError ? (
                <span className="settings-badge">{t('storageUnavailable')}</span>
              ) : (
                <div className="theme-gallery-actions" role="group" aria-label={t('wallpaperManageLabel')}>
                  <button
                    type="button"
                    className="theme-gallery-action-btn"
                    aria-label={t('wallpaperAddAction')}
                    disabled={wallpapers.length >= MAX_WALLPAPERS}
                    onClick={() => setImportOpen(true)}
                  >
                    <Plus size={12} strokeWidth={2} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="theme-gallery-action-btn"
                    aria-label={t('wallpaperRemoveAction')}
                    disabled={!activeWallpaperId || deletingWallpaper}
                    onClick={() => { void deleteSelectedWallpaper(); }}
                  >
                    <Minus size={12} strokeWidth={2} aria-hidden="true" />
                  </button>
                </div>
              )}
            </div>
            {!(native && snapshot.storageError) && (
              <div className="theme-gallery-grid" role="radiogroup" aria-label={t('themePalette')}>
                {THEME_PRESETS.map((preset, index) => {
                  const selected = !activeWallpaperId && preset.id === activeTheme;
                  const presetLabel = snapshot.locale === 'zh-CN' ? preset.name['zh-CN'] : preset.name.en;
                  return (
                    <div key={preset.id} className="theme-gallery-cell">
                      <button
                        ref={(node) => { galleryRefs.current[index] = node; }}
                        type="button"
                        role="radio"
                        className="theme-gallery-card"
                        data-theme-id={preset.id}
                        aria-checked={selected}
                        aria-label={presetLabel}
                        tabIndex={selected ? 0 : -1}
                        onClick={() => selectBuiltinTheme(preset.id)}
                        onKeyDown={(event) => handleGalleryKeyDown(event, index)}
                      >
                        <ThemeCardArt id={preset.id} isDark={isDark} />
                        <span
                          className="theme-card-art-title"
                          style={{ color: themeCardInkColor(preset.id, isDark) }}
                        >
                          {presetLabel}
                        </span>
                      </button>
                    </div>
                  );
                })}
                {wallpapers.map((wp, wpIndex) => {
                  const index = THEME_PRESETS.length + wpIndex;
                  const selected = activeWallpaperId === wp.id;
                  return (
                    <div key={wp.id} className="theme-gallery-cell">
                      <button
                        ref={(node) => { galleryRefs.current[index] = node; }}
                        type="button"
                        role="radio"
                        className="theme-gallery-card"
                        data-wallpaper-id={wp.id}
                        aria-checked={selected}
                        aria-label={wp.name}
                        tabIndex={selected ? 0 : -1}
                        onClick={() => { void selectWallpaper(wp.id); }}
                        onKeyDown={(event) => handleGalleryKeyDown(event, index)}
                      >
                        <img className="theme-card-photo" src={wp.thumbUrl} alt="" decoding="async" />
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>

        <div className="settings-search-row" data-setting-key="appearance.windowOpacity">
          <div className="settings-field settings-appearance-inline-row">
            {native && snapshot.storageError ? (
              <span className="settings-field-content">{t('windowOpacity')}</span>
            ) : (
              <label htmlFor={`${id}-window-opacity`} className="settings-field-content">{t('windowOpacity')}</label>
            )}
            {native && snapshot.storageError ? (
              <span aria-hidden="true" />
            ) : (
              <div className="settings-slider-control">
                <input
                  ref={opacityInputRef}
                  id={`${id}-window-opacity`}
                  type="range"
                  className="settings-slider"
                  min={MIN_WINDOW_OPACITY}
                  max={MAX_WINDOW_OPACITY}
                  step={1}
                  value={localOpacity}
                  aria-valuetext={`${localOpacity}%`}
                  style={{ '--slider-ratio': String(localOpacity / 100) } as CSSProperties}
                  onChange={(event) => previewOpacity(normalizeWindowOpacity(Number(event.target.value)))}
                  onBlur={() => { void commitOpacity(); }}
                />
                <span className="settings-slider-value" aria-hidden="true">{localOpacity}%</span>
              </div>
            )}
            {native && snapshot.storageError ? (
              <span className="settings-badge">{t('storageUnavailable')}</span>
            ) : (
              <button
                type="button"
                className="settings-action"
                disabled={localOpacity === defaultOpacity}
                onClick={() => void commitOpacity(defaultOpacity)}
              >
                {t('windowOpacityReset')}
              </button>
            )}
          </div>
        </div>
      </div>
    </section>

    <section aria-labelledby="settings-menu-bar-heading">
      <div className="settings-section-heading">
        <h2 id="settings-menu-bar-heading">{menuBarHeadingText}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="appearance.showInMenuBar">
          <SettingsField
            htmlFor={showInMenuBarInteractive ? 'show-in-menu-bar' : undefined}
            label={showInMenuBarLabel}
          >
            {renderShowInMenuBarControl()}
          </SettingsField>
        </div>
        {showRecentCopyRow && (
          <div className="settings-search-row" data-setting-key="appearance.showRecentCopyInMenuBar">
            <SettingsField
              htmlFor={showInMenuBarInteractive ? 'show-recent-copy-in-menu-bar' : undefined}
              label={t('showRecentCopyInMenuBar')}
              dimmed={showInMenuBarInteractive && !snapshot.showInMenuBar}
            >
              {renderShowRecentCopyInMenuBarControl()}
            </SettingsField>
          </div>
        )}
      </div>
    </section>

    <section aria-labelledby="settings-list-display-heading">
      <div className="settings-section-heading">
        <h2 id="settings-list-display-heading">{t('settingsListDisplayHeading')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="clipboard.imageHeight">
          <SettingsField label={t('clipboardImageHeight')}>
            {canManage ? (
              <SearchableDropdown
                id="clipboard-image-height"
                value={String(localHeight)}
                valueLabel={heightItems.some((item) => item.code === String(localHeight)) ? undefined : `${localHeight} px`}
                onChange={(value) => void selectImageHeight(value)}
                label={t('clipboardImageHeight')}
                items={heightItems}
                open={openHeight}
                onOpenChange={setOpenHeight}
                t={t}
                side="bottom"
                align="end"
                searchable={false}
                menuWidth={148}
                disabled={savingHeight}
                settings
              />
            ) : (
              <span className="settings-badge">{unavailableLabel}</span>
            )}
          </SettingsField>
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.showInvisibleCharacters">
          <SettingsField
            htmlFor={canManage && optionsState.options ? `${id}-show-invisible` : undefined}
            label={t('clipboardShowInvisibleCharacters')}
            help={t('clipboardShowInvisibleCharactersSubtitle')}
          >
            {canManage && optionsState.options ? (
              <input
                id={`${id}-show-invisible`}
                type="checkbox"
                className="settings-checkbox"
                checked={showInvisibleCharacters}
                aria-disabled={savingInvisible || undefined}
                onChange={(event) => void saveInvisibleCharacters(event.target.checked)}
              />
            ) : (
              <span className="settings-badge">{canManage ? '—' : unavailableLabel}</span>
            )}
          </SettingsField>
        </div>
      </div>
    </section>

    <SmartViewsCard t={t} snapshot={snapshot} native={native} optionsState={optionsState} />

    {importOpen && (
      <WallpaperImportDialog
        t={t}
        native={native}
        command={command}
        onClose={() => setImportOpen(false)}
        onCommitted={handleWallpaperCommitted}
      />
    )}
  </div>;
}
