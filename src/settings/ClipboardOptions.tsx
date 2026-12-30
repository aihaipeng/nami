import { createContext, useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { beginActivity, type ActivityTracker } from '../shared/ActivityBeam';
import type { ViewProps } from '../App';
import { SearchableDropdown } from '../shared/SearchableDropdown';
import type { ClipboardBehaviorSetParams, SmartViewsOptions, WindowPositionMode } from '../shared/contracts';
import {
  DEFAULT_HOVER_PREVIEW_DELAY_MS,
  DEFAULT_MAX_IMAGE_CAPTURE_MB,
  DEFAULT_MAX_TEXT_CAPTURE_MB,
  normalizeClipboardLeftClickAction,
  normalizeClipboardMiddleClickAction,
  normalizeDeleteConfirmPolicy,
  type ClipboardControls,
  type ClipboardLeftClickAction,
  type ClipboardMiddleClickAction,
  type DeleteConfirmPolicy,
  type RecordsOpenFocus,
} from '../shared/clipboardShortcuts';

const TEXT_CAPTURE_MB_PRESETS = [1, 2, 4, 8, 16] as const;
const IMAGE_CAPTURE_MB_PRESETS = [1, 2, 4, 8, 16, 32, 64] as const;
const HOVER_PREVIEW_DELAY_PRESETS = [200, 300, 500, 700, 1000, 1500, 2000, 3000] as const;
import type { Translate } from '../shared/i18n';
import { SettingsField, SettingsPermissionHint, windowPositionItems } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

export type ExcludedApp = { bundleId: string; name: string; iconDataUrl?: string };
export type ClipboardOptionsData = {
  excludedApps: ExcludedApp[];
  ignoredPasteboardTypes?: string[];
  ignoredRegexps?: string[];
  pasteAsPlainText: boolean;
  leftClickAction?: ClipboardLeftClickAction;
  middleClickAction?: ClipboardMiddleClickAction;
  hoverPreviewEnabled?: boolean;
  hoverPreviewDelayMs?: number;
  linkPreviewEnabled?: boolean;
  smartViews?: SmartViewsOptions;
  autoImageOcr?: boolean;
  deleteConfirmPolicy?: DeleteConfirmPolicy;
  keepSearchOnHide?: boolean;
  keepFilterOnHide?: boolean;
  showInvisibleCharacters?: boolean;
  maxTextSizeMb?: number;
  maxImageSizeMb?: number;
};
export const DEFAULT_MACOS_EXCLUDED_APP_BUNDLE_IDS = [
  'com.apple.Passwords',
  'com.apple.keychainaccess',
] as const;

export const DEFAULT_IGNORED_PASTEBOARD_TYPES = [
  'Pasteboard generator type',
  'com.agilebits.onepassword',
  'com.typeit4me.clipping',
  'de.petermaurer.TransientPasteboardType',
  'net.antelle.keeweb',
  'com.apple.is-remote-clipboard',
] as const;

type RememberOnHideMode = 'both' | 'searchOnly' | 'filterOnly' | 'none';

function toRememberMode(keepSearch: boolean, keepFilter: boolean): RememberOnHideMode {
  if (keepSearch && keepFilter) return 'both';
  if (keepSearch) return 'searchOnly';
  if (keepFilter) return 'filterOnly';
  return 'none';
}

function fromRememberMode(mode: RememberOnHideMode): { keepSearchOnHide: boolean; keepFilterOnHide: boolean } {
  switch (mode) {
    case 'both': return { keepSearchOnHide: true, keepFilterOnHide: true };
    case 'searchOnly': return { keepSearchOnHide: true, keepFilterOnHide: false };
    case 'filterOnly': return { keepSearchOnHide: false, keepFilterOnHide: true };
    case 'none': return { keepSearchOnHide: false, keepFilterOnHide: false };
  }
}

function controlsOptionsPatch(controls: ClipboardControls): Partial<ClipboardOptionsData> {
  return {
    ...(controls.leftClickAction !== undefined ? { leftClickAction: controls.leftClickAction } : {}),
    ...(controls.middleClickAction !== undefined ? { middleClickAction: controls.middleClickAction } : {}),
    ...(controls.hoverPreviewEnabled !== undefined ? { hoverPreviewEnabled: controls.hoverPreviewEnabled } : {}),
    ...(controls.hoverPreviewDelayMs !== undefined ? { hoverPreviewDelayMs: controls.hoverPreviewDelayMs } : {}),
    ...(controls.linkPreviewEnabled !== undefined ? { linkPreviewEnabled: controls.linkPreviewEnabled } : {}),
    ...(controls.smartViews !== undefined ? { smartViews: controls.smartViews } : {}),
    ...(controls.autoImageOcr !== undefined ? { autoImageOcr: controls.autoImageOcr } : {}),
    ...(controls.deleteConfirmPolicy !== undefined ? { deleteConfirmPolicy: controls.deleteConfirmPolicy } : {}),
    ...(controls.keepSearchOnHide !== undefined ? { keepSearchOnHide: controls.keepSearchOnHide } : {}),
    ...(controls.keepFilterOnHide !== undefined ? { keepFilterOnHide: controls.keepFilterOnHide } : {}),
    ...(controls.showInvisibleCharacters !== undefined ? { showInvisibleCharacters: controls.showInvisibleCharacters } : {}),
  };
}

export interface ClipboardOptionsCache {
  current?: ClipboardOptionsData;
}

export const ClipboardOptionsCacheContext = createContext<ClipboardOptionsCache | null>(null);

export function useClipboardOptions(available: boolean, activity?: ActivityTracker) {
  const cache = useContext(ClipboardOptionsCacheContext);
  const [options, setOptionsState] = useState<ClipboardOptionsData | undefined>(() => (available ? cache?.current : undefined));
  const [loadError, setLoadError] = useState(false);
  const [revision, reload] = useState(0);
  const [silentRevision, silentReload] = useState(0);
  const activityRef = useRef(activity);
  activityRef.current = activity;
  const requestSeq = useRef(0);
  const latestControlsRef = useRef<Partial<ClipboardOptionsData> | null>(null);
  const lastRevisionRef = useRef(revision);

  const setOptions = useCallback((
    updater: ClipboardOptionsData | undefined | ((previous: ClipboardOptionsData | undefined) => ClipboardOptionsData | undefined),
  ) => {
    setOptionsState((previous) => {
      const next = typeof updater === 'function' ? updater(previous) : updater;
      if (cache) cache.current = next;
      return next;
    });
  }, [cache]);

  useEffect(() => {
    if (!available) return;
    let current = true;
    const seq = ++requestSeq.current;
    const showActivity = (lastRevisionRef.current !== revision || revision === 0) && !cache?.current;
    lastRevisionRef.current = revision;
    const endActivity = showActivity ? beginActivity(activityRef.current) : () => {};
    void invoke<ClipboardOptionsData>('clipboard_options_get')
      .then((value) => {
        if (!current || seq !== requestSeq.current) return;
        if (!value) {
          setOptions(value);
          return;
        }
        const merged: ClipboardOptionsData = { ...value };
        const patch = latestControlsRef.current;
        if (patch) {
          for (const [key, fieldValue] of Object.entries(patch)) {
            if (fieldValue !== undefined && merged[key as keyof ClipboardOptionsData] === undefined) {
              (merged as Record<string, unknown>)[key] = fieldValue;
            }
          }
        }
        setOptions(merged);
      }, () => {
        if (current && seq === requestSeq.current) setLoadError(true);
      })
      .finally(endActivity);
    return () => { current = false; endActivity(); };
  }, [available, revision, silentRevision, cache, setOptions]);

  useEffect(() => {
    if (!available) return;
    let disposed = false;
    let remove: (() => void) | undefined;
    void listen<ClipboardControls>('clipboard_controls_changed', ({ payload }) => {
      if (disposed || !payload) return;
      const patch = controlsOptionsPatch(payload);
      latestControlsRef.current = patch;
      setOptions((previous) => (previous ? { ...previous, ...patch } : previous));
      silentReload((value) => value + 1);
    }).then((unlisten) => {
      if (disposed) unlisten();
      else remove = unlisten;
    }).catch(() => {});
    return () => {
      disposed = true;
      remove?.();
    };
  }, [available, setOptions]);

  return {
    options,
    setOptions,
    loadError,
    refresh: () => { silentReload((value) => value + 1); },
    retry: () => { setLoadError(false); reload((value) => value + 1); },
  };
}

export type OptionsState = ReturnType<typeof useClipboardOptions>;

function buildMbItems(presets: readonly number[], defaultValue: number, unit: string, defaultTag: string) {
  return presets.map((mb) => ({
    code: String(mb),
    name: `${mb} ${unit}`,
    ...(mb === defaultValue ? { hint: defaultTag } : {}),
  }));
}

export function ClipboardCaptureSizeLimits({
  t,
  state,
  available,
  unavailableLabel,
  textDimmed = false,
  imageDimmed = false,
}: {
  t: Translate;
  state: OptionsState;
  available: boolean;
  unavailableLabel: string;
  textDimmed?: boolean;
  imageDimmed?: boolean;
}) {
  const toast = useSettingsToast();
  const [openMenu, setOpenMenu] = useState<'textLimit' | 'imageLimit' | null>(null);
  const [savingField, setSavingField] = useState<'textLimit' | 'imageLimit' | null>(null);
  const options = state.options;
  const maxTextSizeMb = options?.maxTextSizeMb ?? DEFAULT_MAX_TEXT_CAPTURE_MB;
  const maxImageSizeMb = options?.maxImageSizeMb ?? DEFAULT_MAX_IMAGE_CAPTURE_MB;
  const unit = t('storageUnitMb');
  const defaultTag = t('settingsDefaultTag');

  const textLimitItems = useMemo(
    () => buildMbItems(TEXT_CAPTURE_MB_PRESETS, DEFAULT_MAX_TEXT_CAPTURE_MB, unit, defaultTag),
    [unit, defaultTag],
  );
  const imageLimitItems = useMemo(
    () => buildMbItems(IMAGE_CAPTURE_MB_PRESETS, DEFAULT_MAX_IMAGE_CAPTURE_MB, unit, defaultTag),
    [unit, defaultTag],
  );

  async function saveTextLimit(code: string) {
    const value = Number(code);
    if (!available || !options || !Number.isInteger(value) || value === maxTextSizeMb || savingField) return;
    setSavingField('textLimit');
    try {
      await invoke('clipboard_capture_limits_set', { maxTextSizeMb: value });
      state.setOptions((previous) => previous && { ...previous, maxTextSizeMb: value });
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
    } finally {
      setSavingField(null);
    }
  }

  async function saveImageLimit(code: string) {
    const value = Number(code);
    if (!available || !options || !Number.isInteger(value) || value === maxImageSizeMb || savingField) return;
    setSavingField('imageLimit');
    try {
      await invoke('clipboard_capture_limits_set', { maxImageSizeMb: value });
      state.setOptions((previous) => previous && { ...previous, maxImageSizeMb: value });
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
    } finally {
      setSavingField(null);
    }
  }

  return <>
    <div className="settings-search-row" data-setting-key="clipboard.maxTextSize">
      <SettingsField
        label={t('clipboardMaxTextSize')}
        help={t('clipboardMaxTextSizeHelp')}
        dimmed={!available || textDimmed}
      >
        {available && options ? (
          <SearchableDropdown
            id="clipboard-max-text-size"
            value={String(maxTextSizeMb)}
            valueLabel={textLimitItems.some((item) => item.code === String(maxTextSizeMb)) ? undefined : `${maxTextSizeMb} ${unit}`}
            onChange={(value) => void saveTextLimit(value)}
            label={t('clipboardMaxTextSize')}
            items={textLimitItems}
            open={openMenu === 'textLimit'}
            onOpenChange={(next) => setOpenMenu(next ? 'textLimit' : null)}
            t={t}
            side="bottom"
            align="end"
            searchable={false}
            menuWidth={148}
            disabled={textDimmed || savingField === 'textLimit'}
            settings
          />
        ) : (
          <span className="settings-badge">{available ? '—' : unavailableLabel}</span>
        )}
      </SettingsField>
    </div>

    <div className="settings-search-row" data-setting-key="clipboard.maxImageSize">
      <SettingsField
        label={t('clipboardMaxImageSize')}
        help={t('clipboardMaxImageSizeHelp')}
        dimmed={!available || imageDimmed}
      >
        {available && options ? (
          <SearchableDropdown
            id="clipboard-max-image-size"
            value={String(maxImageSizeMb)}
            valueLabel={imageLimitItems.some((item) => item.code === String(maxImageSizeMb)) ? undefined : `${maxImageSizeMb} ${unit}`}
            onChange={(value) => void saveImageLimit(value)}
            label={t('clipboardMaxImageSize')}
            items={imageLimitItems}
            open={openMenu === 'imageLimit'}
            onOpenChange={(next) => setOpenMenu(next ? 'imageLimit' : null)}
            t={t}
            side="bottom"
            align="end"
            searchable={false}
            menuWidth={148}
            disabled={imageDimmed || savingField === 'imageLimit'}
            settings
          />
        ) : (
          <span className="settings-badge">{available ? '—' : unavailableLabel}</span>
        )}
      </SettingsField>
    </div>
  </>;
}

export function InteractionBehaviorSettings({
  t,
  state,
  available,
  platformAvailable,
  storageUnavailable = false,
  locale,
  windowPositionMode = 'mouse',
  recordsOpenFocus,
  initialHoverPreviewEnabled,
  command,
  needsAccessibilityPermission = false,
  native = true,
  afterWindowSection,
}: {
  t: Translate;
  state: OptionsState;
  available?: boolean;
  platformAvailable: boolean;
  storageUnavailable?: boolean;
  locale: string;
  windowPositionMode?: WindowPositionMode;
  recordsOpenFocus: RecordsOpenFocus;
  initialHoverPreviewEnabled?: boolean;
  command: ViewProps['command'];
  needsAccessibilityPermission?: boolean;
  native?: boolean;
  afterWindowSection?: ReactNode;
}) {
  const toast = useSettingsToast();
  const [openMenu, setOpenMenu] = useState<'windowPosition' | 'focus' | 'remember' | 'pasteFormat' | 'leftClick' | 'middleClick' | 'deleteConfirm' | 'previewDelay' | null>(null);
  const [savingField, setSavingField] = useState<'remember' | 'pasteFormat' | 'leftClick' | 'middleClick' | 'autoPreview' | 'previewDelay' | 'deleteConfirm' | null>(null);
  const behaviorPending = useRef(false);
  const id = useId();
  const options = state.options;
  const canConfigurePreview = available ?? platformAvailable;
  const leftClickAction = normalizeClipboardLeftClickAction(options?.leftClickAction);
  const middleClickAction = normalizeClipboardMiddleClickAction(options?.middleClickAction);
  const deleteConfirmPolicy = normalizeDeleteConfirmPolicy(options?.deleteConfirmPolicy);
  const keepSearchOnHide = options?.keepSearchOnHide !== false;
  const keepFilterOnHide = options?.keepFilterOnHide !== false;
  const rememberMode = toRememberMode(keepSearchOnHide, keepFilterOnHide);
  const hoverPreviewEnabled = (options?.hoverPreviewEnabled ?? initialHoverPreviewEnabled) !== false;
  const savedDelay = options?.hoverPreviewDelayMs ?? DEFAULT_HOVER_PREVIEW_DELAY_MS;

  useEffect(() => {
    setOpenMenu(null);
  }, [locale]);

  const previewDelayItems = useMemo(() => {
    const defaultTag = t('settingsDefaultTag');
    return HOVER_PREVIEW_DELAY_PRESETS.map((ms) => ({
      code: String(ms),
      name: `${ms} ms`,
      ...(ms === DEFAULT_HOVER_PREVIEW_DELAY_MS ? { hint: defaultTag } : {}),
    }));
  }, [t]);

  async function changeBehavior(
    field: 'pasteFormat' | 'leftClick' | 'middleClick' | 'autoPreview' | 'previewDelay' | 'deleteConfirm',
    next: ClipboardBehaviorSetParams,
  ) {
    if (!options || behaviorPending.current) return;
    if ('pasteAsPlainText' in next && next.pasteAsPlainText === options.pasteAsPlainText) return;
    if ('leftClickAction' in next && next.leftClickAction === leftClickAction) return;
    if ('middleClickAction' in next && next.middleClickAction === middleClickAction) return;
    if ('hoverPreviewEnabled' in next && next.hoverPreviewEnabled === hoverPreviewEnabled) return;
    if ('hoverPreviewDelayMs' in next && next.hoverPreviewDelayMs === savedDelay) return;
    if ('deleteConfirmPolicy' in next && next.deleteConfirmPolicy === deleteConfirmPolicy) return;
    behaviorPending.current = true;
    setSavingField(field);
    try {
      await invoke('clipboard_behavior_set', next);
      state.setOptions((previous) => previous && { ...previous, ...next });
    } catch { toast.error(t('clipboardSettingsSaveFailed')); }
    finally { behaviorPending.current = false; setSavingField(null); }
  }

  async function changeRememberOnHide(nextMode: RememberOnHideMode) {
    if (!options || behaviorPending.current || nextMode === rememberMode) return;
    const target = fromRememberMode(nextMode);
    behaviorPending.current = true;
    setSavingField('remember');
    try {
      if (target.keepSearchOnHide !== keepSearchOnHide) {
        await invoke('clipboard_behavior_set', { keepSearchOnHide: target.keepSearchOnHide });
        state.setOptions((previous) => previous && { ...previous, keepSearchOnHide: target.keepSearchOnHide });
      }
      if (target.keepFilterOnHide !== keepFilterOnHide) {
        await invoke('clipboard_behavior_set', { keepFilterOnHide: target.keepFilterOnHide });
        state.setOptions((previous) => previous && { ...previous, keepFilterOnHide: target.keepFilterOnHide });
      }
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
    } finally {
      behaviorPending.current = false;
      setSavingField(null);
    }
  }

  const rememberItems: { code: RememberOnHideMode; name: string }[] = [
    { code: 'both', name: t('clipboardRememberBoth') },
    { code: 'searchOnly', name: t('clipboardRememberSearchOnly') },
    { code: 'filterOnly', name: t('clipboardRememberFilterOnly') },
    { code: 'none', name: t('clipboardRememberNone') },
  ];
  const pasteFormats = [{ code: 'original', name: t('clipboardPasteOriginal') }, { code: 'plain', name: t('clipboardPastePlain') }];
  const leftClickActionItems: { code: ClipboardLeftClickAction; name: string }[] = [
    { code: 'clickPaste', name: t('clipboardLeftClickPaste') },
    { code: 'doubleClickPaste', name: t('clipboardLeftDoubleClickPaste') },
    { code: 'clickCopy', name: t('clipboardLeftClickCopy') },
    { code: 'doubleClickCopy', name: t('clipboardLeftDoubleClickCopy') },
    { code: 'none', name: t('clipboardMouseActionNone') },
  ];
  const middleClickActionItems: { code: ClipboardMiddleClickAction; name: string }[] = [
    { code: 'none', name: t('clipboardMouseActionNone') },
    { code: 'paste', name: t('clipboardMouseActionPaste') },
    { code: 'copy', name: t('clipboardMouseActionCopy') },
    { code: 'toggleDetail', name: t('clipboardMouseActionToggleDetail') },
  ];
  const deleteConfirmPolicyItems: { code: DeleteConfirmPolicy; name: string }[] = [
    { code: 'marked', name: t('clipboardDeleteConfirmMarked') },
    { code: 'always', name: t('clipboardDeleteConfirmAlways') },
    { code: 'never', name: t('clipboardDeleteConfirmNever') },
  ];

  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');
  const unavailable = <span className="settings-badge">{platformAvailable ? '—' : unavailableLabel}</span>;
  const previewUnavailable = <span className="settings-badge">{canConfigurePreview ? '—' : unavailableLabel}</span>;
  const toggleBehaviorMenu = (menu: 'remember' | 'pasteFormat' | 'leftClick' | 'middleClick' | 'deleteConfirm' | 'previewDelay') => (next: boolean) => {
    if (!next || !behaviorPending.current) setOpenMenu(next ? menu : null);
  };

  const needsLeftClickAccessibility = needsAccessibilityPermission
    && Boolean(canConfigurePreview && options)
    && (leftClickAction === 'clickPaste' || leftClickAction === 'doubleClickPaste');
  const needsMiddleClickAccessibility = needsAccessibilityPermission
    && Boolean(canConfigurePreview && options)
    && middleClickAction === 'paste';
  const needsCursorAccessibility = needsAccessibilityPermission
    && !storageUnavailable
    && windowPositionMode === 'cursor';

  return <>
    <section aria-labelledby="clipboard-window-search-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-window-search-heading">{t('clipboardWindowSearch')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="clipboard.windowPosition">
          <SettingsField label={t('windowPosition')}>
            {storageUnavailable ? <span className="settings-badge">{t('storageUnavailable')}</span> :
              <SearchableDropdown
                id="clipboard-window-position-mode"
                value={windowPositionMode}
                onChange={(mode) => void command('window_position_mode_set', { mode: mode as WindowPositionMode })}
                label={t('windowPosition')}
                items={windowPositionItems(t)}
                open={openMenu === 'windowPosition'}
                onOpenChange={(next) => setOpenMenu(next ? 'windowPosition' : null)}
                t={t}
                side="bottom"
                align="end"
                searchable={false}
                settings
              />}
          </SettingsField>
          {needsCursorAccessibility && <SettingsPermissionHint
            message={t('permissionRequiredAccessibility')}
            actionLabel={t('requestPermission')}
            disabled={!native}
            onAuthorize={() => void command('permission_request', { permission: 'accessibility' })}
          />}
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.openFocus">
          <SettingsField label={t('recordsOpenFocus')}>
            {storageUnavailable ? <span className="settings-badge">{t('storageUnavailable')}</span> :
              <SearchableDropdown
                id="records-open-focus"
                value={recordsOpenFocus}
                onChange={(focus) => void command('records_open_focus_set', { focus: focus as RecordsOpenFocus })}
                label={t('recordsOpenFocus')}
                items={[{ code: 'search', name: t('recordsFocusSearch') }, { code: 'list', name: t('recordsFocusList') }]}
                open={openMenu === 'focus'}
                onOpenChange={(next) => setOpenMenu(next ? 'focus' : null)}
                t={t}
                side="bottom"
                align="end"
                searchable={false}
                settings
              />}
          </SettingsField>
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.rememberOnHide">
          <SettingsField
            label={t('clipboardRememberOnHide')}
            className="clipboard-option-row"
          >
            {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'remember' || undefined}>
              <SearchableDropdown
                id={`${id}-remember-on-hide`}
                value={rememberMode}
                label={t('clipboardRememberOnHide')}
                items={rememberItems}
                t={t}
                settings
                searchable={false}
                side="bottom"
                align="end"
                menuWidth={196}
                open={openMenu === 'remember'}
                onOpenChange={toggleBehaviorMenu('remember')}
                onChange={(value) => void changeRememberOnHide(value as RememberOnHideMode)}
              />
            </div> : previewUnavailable}
          </SettingsField>
        </div>
      </div>
    </section>

    {afterWindowSection}

    <section aria-labelledby="clipboard-paste-actions-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-paste-actions-heading">{t('clipboardPasteActions')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="clipboard.pasteFormat">
          <SettingsField label={t('clipboardPasteFormat')} className="clipboard-option-row">
            {platformAvailable && options ? <div className="clipboard-picker" data-pending={savingField === 'pasteFormat' || undefined}>
              <SearchableDropdown
                id={`${id}-paste-format`}
                value={options.pasteAsPlainText ? 'plain' : 'original'}
                label={t('clipboardPasteFormat')}
                items={pasteFormats}
                t={t}
                settings
                searchable={false}
                side="bottom"
                align="end"
                menuWidth={210}
                open={openMenu === 'pasteFormat'}
                onOpenChange={toggleBehaviorMenu('pasteFormat')}
                onChange={(value) => void changeBehavior('pasteFormat', { pasteAsPlainText: value === 'plain' })}
              />
            </div> : unavailable}
          </SettingsField>
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.leftClickAction">
          <SettingsField label={t('clipboardLeftClickAction')} className="clipboard-option-row">
            {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'leftClick' || undefined}>
              <SearchableDropdown
                id={`${id}-left-click`}
                value={leftClickAction}
                label={t('clipboardLeftClickAction')}
                items={leftClickActionItems}
                t={t}
                settings
                searchable={false}
                side="bottom"
                align="end"
                menuWidth={210}
                open={openMenu === 'leftClick'}
                onOpenChange={toggleBehaviorMenu('leftClick')}
                onChange={(value) => void changeBehavior('leftClick', { leftClickAction: value as ClipboardLeftClickAction })}
              />
            </div> : previewUnavailable}
          </SettingsField>
          {needsLeftClickAccessibility && <SettingsPermissionHint
            message={t('permissionRequiredAccessibility')}
            actionLabel={t('requestPermission')}
            disabled={!native}
            onAuthorize={() => void command('permission_request', { permission: 'accessibility' })}
          />}
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.middleClickAction">
          <SettingsField label={t('clipboardMiddleClickAction')} className="clipboard-option-row">
            {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'middleClick' || undefined}>
              <SearchableDropdown
                id={`${id}-middle-click`}
                value={middleClickAction}
                label={t('clipboardMiddleClickAction')}
                items={middleClickActionItems}
                t={t}
                settings
                searchable={false}
                side="bottom"
                align="end"
                menuWidth={196}
                open={openMenu === 'middleClick'}
                onOpenChange={toggleBehaviorMenu('middleClick')}
                onChange={(value) => void changeBehavior('middleClick', { middleClickAction: value as ClipboardMiddleClickAction })}
              />
            </div> : previewUnavailable}
          </SettingsField>
          {needsMiddleClickAccessibility && <SettingsPermissionHint
            message={t('permissionRequiredAccessibility')}
            actionLabel={t('requestPermission')}
            disabled={!native}
            onAuthorize={() => void command('permission_request', { permission: 'accessibility' })}
          />}
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.deleteConfirmPolicy">
          <SettingsField label={t('clipboardDeleteConfirmPolicy')} className="clipboard-option-row">
            {canConfigurePreview && options ? <div className="clipboard-picker" data-pending={savingField === 'deleteConfirm' || undefined}>
              <SearchableDropdown
                id={`${id}-delete-confirm`}
                value={deleteConfirmPolicy}
                label={t('clipboardDeleteConfirmPolicy')}
                items={deleteConfirmPolicyItems}
                t={t}
                settings
                searchable={false}
                side="bottom"
                align="end"
                menuWidth={210}
                open={openMenu === 'deleteConfirm'}
                onOpenChange={toggleBehaviorMenu('deleteConfirm')}
                onChange={(value) => void changeBehavior('deleteConfirm', { deleteConfirmPolicy: value as DeleteConfirmPolicy })}
              />
            </div> : previewUnavailable}
          </SettingsField>
        </div>
      </div>
    </section>

    <section aria-labelledby="clipboard-display-preview-heading">
      <div className="settings-section-heading clipboard-section-heading">
        <h2 id="clipboard-display-preview-heading">{t('settingsQuickPreviewHeading')}</h2>
      </div>
      <div className="settings-group">
        <div className="settings-search-row" data-setting-key="clipboard.autoPreview">
          <SettingsField
            htmlFor={canConfigurePreview && options ? `${id}-auto-preview` : undefined}
            label={t('clipboardAutoPreview')}
          >
            {canConfigurePreview && options ? (
              <input
                id={`${id}-auto-preview`}
                type="checkbox"
                className="settings-checkbox clipboard-behavior-checkbox"
                checked={hoverPreviewEnabled}
                aria-disabled={savingField === 'autoPreview' || undefined}
                onChange={(event) => { if (!behaviorPending.current) void changeBehavior('autoPreview', { hoverPreviewEnabled: event.target.checked }); }}
              />
            ) : previewUnavailable}
          </SettingsField>
        </div>

        <div className="settings-search-row" data-setting-key="clipboard.previewDelay">
          <SettingsField
            label={t('clipboardPreviewDelay')}
            dimmed={!hoverPreviewEnabled}
          >
            {canConfigurePreview && options ? (
              <SearchableDropdown
                id={`${id}-preview-delay`}
                value={String(savedDelay)}
                valueLabel={previewDelayItems.some((item) => item.code === String(savedDelay)) ? undefined : `${savedDelay} ms`}
                label={t('clipboardPreviewDelay')}
                items={previewDelayItems}
                t={t}
                settings
                searchable={false}
                side="bottom"
                align="end"
                menuWidth={148}
                disabled={!hoverPreviewEnabled || savingField === 'previewDelay'}
                open={openMenu === 'previewDelay'}
                onOpenChange={toggleBehaviorMenu('previewDelay')}
                onChange={(value) => { if (!behaviorPending.current) void changeBehavior('previewDelay', { hoverPreviewDelayMs: Number(value) }); }}
              />
            ) : previewUnavailable}
          </SettingsField>
        </div>
      </div>
    </section>
  </>;
}
