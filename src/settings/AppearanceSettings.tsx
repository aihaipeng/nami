import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Contrast, Moon, Sun } from 'lucide-react';
import type { ViewProps } from '../App';
import {
  DEFAULT_WINDOW_OPACITY,
  MAX_WINDOW_OPACITY,
  MIN_WINDOW_OPACITY,
  normalizeWindowOpacity,
  type AppearanceMode,
  type Locale,
  type ThemeId,
} from '../shared/contracts';
import {
  DEFAULT_CLIPBOARD_IMAGE_HEIGHT,
  normalizeClipboardImageHeight,
} from '../shared/clipboardShortcuts';

const IMAGE_HEIGHT_PRESETS = [32, 40, 50, 64, 80, 100, 120, 150, 200] as const;
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { normalizeThemeId, THEME_PRESETS, themeDisplayName } from '../themes';
import { registerSettingsFlush } from './autoSave';
import { useClipboardOptions } from './ClipboardOptions';
import { SettingsField, SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';
import { SmartViewsCard } from './SmartViewsSettings';

function nextThemeSwatchIndex(key: string, index: number, count: number): number | null {
  switch (key) {
    case 'ArrowRight':
    case 'ArrowDown':
      return (index + 1) % count;
    case 'ArrowLeft':
    case 'ArrowUp':
      return (index - 1 + count) % count;
    default:
      return null;
  }
}

function ThemeDotPicker({ activeTheme, locale, label, onSelect }: {
  activeTheme: ThemeId;
  locale: Locale;
  label: string;
  onSelect: (next: ThemeId) => void;
}) {
  const dotRefs = useRef<(HTMLButtonElement | null)[]>([]);
  return <div className="appearance-theme-dots" role="radiogroup" aria-label={label}>
    {THEME_PRESETS.map((preset, index) => {
      const selected = preset.id === activeTheme;
      const name = themeDisplayName(preset, locale);
      return <button
        key={preset.id}
        ref={(node) => { dotRefs.current[index] = node; }}
        type="button"
        role="radio"
        className="appearance-theme-dot"
        data-theme-id={preset.id}
        aria-checked={selected}
        aria-label={name}
        data-tooltip={name}
        data-tooltip-side="top"
        tabIndex={selected ? 0 : -1}
        style={{ background: preset.swatchGradient }}
        onClick={() => onSelect(preset.id)}
        onKeyDown={(event) => {
          const nextIndex = nextThemeSwatchIndex(event.key, index, THEME_PRESETS.length);
          if (nextIndex === null) return;
          event.preventDefault();
          dotRefs.current[nextIndex]?.focus({ preventScroll: true });
          onSelect(THEME_PRESETS[nextIndex].id);
        }}
      />;
    })}
  </div>;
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
  const [openAppearance, setOpenAppearance] = useState(false);
  const [openHeight, setOpenHeight] = useState(false);
  const [savingHeight, setSavingHeight] = useState(false);
  const [savingInvisible, setSavingInvisible] = useState(false);
  const [savingMenuBar, setSavingMenuBar] = useState(false);
  const [savingRecentCopyMenuBar, setSavingRecentCopyMenuBar] = useState(false);
  const canManage = native && !snapshot.storageError;
  const storageUnavailable = Boolean(snapshot.storageError);
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');
  const optionsState = useClipboardOptions(canManage, activity);
  const activeTheme = normalizeThemeId(snapshot.theme);
  const savedOpacity = normalizeWindowOpacity(snapshot.windowOpacity);
  const savedOpacityRef = useRef(savedOpacity);
  savedOpacityRef.current = savedOpacity;
  const [localOpacity, setLocalOpacity] = useState(savedOpacity);
  const opacityInputRef = useRef<HTMLInputElement>(null);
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
    setOpenAppearance(false);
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

  async function saveShowInMenuBar(visible: boolean) {
    if (!native || !snapshot.capabilities.menuBarToggle || snapshot.storageError || savingMenuBar) return;
    setSavingMenuBar(true);
    try { await invoke('show_in_menu_bar_set', { visible }); }
    catch { toast.error(t('showInMenuBarFailed')); }
    finally { setSavingMenuBar(false); }
  }

  async function saveShowRecentCopyInMenuBar(enabled: boolean) {
    if (!native || !snapshot.capabilities.menuBarToggle || snapshot.storageError || !snapshot.showInMenuBar || savingRecentCopyMenuBar) return;
    setSavingRecentCopyMenuBar(true);
    try { await invoke('show_recent_copy_in_menu_bar_set', { enabled }); }
    catch { toast.error(t('showRecentCopyInMenuBarFailed')); }
    finally { setSavingRecentCopyMenuBar(false); }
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
      onChange={(event) => void saveShowInMenuBar(event.target.checked)}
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

  function selectTheme(next: ThemeId) {
    if (next === activeTheme) return;
    void command('theme_set', { theme: next });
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
          <div className="settings-field settings-appearance-inline-row" data-setting-key="general.theme">
            <span className="settings-field-content">{t('themePalette')}</span>
            {native && snapshot.storageError ? (
              <span aria-hidden="true" />
            ) : (
              <ThemeDotPicker
                activeTheme={activeTheme}
                locale={snapshot.locale}
                label={t('themePalette')}
                onSelect={selectTheme}
              />
            )}
            {native && snapshot.storageError ? (
              <span className="settings-badge">{t('storageUnavailable')}</span>
            ) : (
              <SearchableDropdown
                id="interface-appearance"
                value={snapshot.appearance ?? 'system'}
                onChange={(mode) => void command('appearance_set', { mode: mode as AppearanceMode })}
                label={t('appearance')}
                items={[
                  { code: 'system', name: t('appearanceSystem'), leading: <Contrast aria-hidden="true" /> },
                  { code: 'light', name: t('appearanceLight'), leading: <Sun aria-hidden="true" /> },
                  { code: 'dark', name: t('appearanceDark'), leading: <Moon aria-hidden="true" /> },
                ]}
                open={openAppearance}
                onOpenChange={setOpenAppearance}
                t={t}
                side="bottom"
                align="end"
                searchable={false}
                settings
              />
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
                disabled={localOpacity === DEFAULT_WINDOW_OPACITY}
                onClick={() => void commitOpacity(DEFAULT_WINDOW_OPACITY)}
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
        <h2 id="settings-menu-bar-heading">{t('settingsMenuBarHeading')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="appearance.showInMenuBar">
          <SettingsField
            htmlFor={showInMenuBarInteractive ? 'show-in-menu-bar' : undefined}
            label={t('showInMenuBar')}
          >
            {renderShowInMenuBarControl()}
          </SettingsField>
        </div>
        <div className="settings-search-row" data-setting-key="appearance.showRecentCopyInMenuBar">
          <SettingsField
            htmlFor={showInMenuBarInteractive ? 'show-recent-copy-in-menu-bar' : undefined}
            label={t('showRecentCopyInMenuBar')}
            dimmed={showInMenuBarInteractive && !snapshot.showInMenuBar}
          >
            {renderShowRecentCopyInMenuBarControl()}
          </SettingsField>
        </div>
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
  </div>;
}
