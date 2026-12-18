import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Contrast, Moon, Sun } from 'lucide-react';
import type { ViewProps } from '../App';
import type { AppearanceMode, Locale, ThemeId } from '../shared/contracts';
import {
  DEFAULT_CLIPBOARD_IMAGE_HEIGHT,
  MAX_CLIPBOARD_IMAGE_HEIGHT,
  MIN_CLIPBOARD_IMAGE_HEIGHT,
  normalizeClipboardImageHeight,
} from '../shared/clipboardShortcuts';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import { normalizeThemeId, THEME_PRESETS, themeDisplayName } from '../themes';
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
  const canManage = native && !snapshot.storageError;
  const storageUnavailable = Boolean(snapshot.storageError);
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');
  const optionsState = useClipboardOptions(canManage, activity);
  const activeTheme = normalizeThemeId(snapshot.theme);
  const savedImageHeight = normalizeClipboardImageHeight(snapshot.clipboardControls.imageHeight);
  const [localHeight, setLocalHeight] = useState(savedImageHeight);
  useEffect(() => { setLocalHeight(savedImageHeight); }, [savedImageHeight]);
  useEffect(() => {
    setOpenAppearance(false);
    setOpenHeight(false);
  }, [snapshot.locale]);

  const heightItems = useMemo(() => {
    const defaultTag = t('settingsDefaultTag');
    const list: { code: string; name: string; hint?: string }[] = [];
    for (let px = MIN_CLIPBOARD_IMAGE_HEIGHT; px <= MAX_CLIPBOARD_IMAGE_HEIGHT; px += 1) {
      list.push({
        code: String(px),
        name: `${px} px`,
        ...(px === DEFAULT_CLIPBOARD_IMAGE_HEIGHT ? { hint: defaultTag } : {}),
      });
    }
    return list;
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
        <h2 id="settings-appearance-heading">{t('appearance')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="general.appearance">
          <div className="settings-field settings-appearance-inline-row" data-setting-key="general.theme">
            <span className="settings-field-main">
              <span className="settings-field-content">{t('themePalette')}</span>
            </span>
            {native && snapshot.storageError ? (
              <span className="settings-badge">{t('storageUnavailable')}</span>
            ) : (
              <div className="appearance-inline-controls">
                <ThemeDotPicker
                  activeTheme={activeTheme}
                  locale={snapshot.locale}
                  label={t('themePalette')}
                  onSelect={selectTheme}
                />
                <span className="appearance-inline-sep" aria-hidden="true" />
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
              </div>
            )}
          </div>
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
