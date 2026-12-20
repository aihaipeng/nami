import { useId, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import {
  Braces,
  CalendarClock,
  ChevronRight,
  Clock,
  FileText,
  Image as ImageIcon,
  KeyRound,
  Link,
  Palette,
  Pipette,
  QrCode,
  Table2,
} from 'lucide-react';
import type { ViewProps } from '../App';
import {
  ApiTextIcon,
  IdTextIcon,
  IpTextIcon,
  MarkdownTextIcon,
  NumberTextIcon,
  SvgTextIcon,
  WebUrlIcon,
} from '../clipboard/TextKindIcons';
import {
  resolveSmartViews,
  SMART_VIEW_GROUP_ITEMS,
  type SmartViewsGroupKey,
  type SmartViewsItemKey,
  type SmartViewsOptions,
  type SmartViewsPatch,
  type SmartViewToggleKey,
} from '../shared/smartViews';
import type { OptionsState } from './ClipboardOptions';
import { SettingsHelpTip } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

type SmartViewId = SmartViewsItemKey | 'linkPreview';

function SmartViewIcon({ id }: { id: SmartViewId }) {
  switch (id) {
    case 'markdown': return <MarkdownTextIcon />;
    case 'table': return <Table2 aria-hidden="true" />;
    case 'filePreview': return <FileText aria-hidden="true" />;
    case 'dateTime': return <Clock aria-hidden="true" />;
    case 'linkPreview': return <WebUrlIcon />;
    case 'urlParams': return <Link aria-hidden="true" />;
    case 'imageFilePreview': return <ImageIcon aria-hidden="true" />;
    case 'inlineImage': return <SvgTextIcon />;
    case 'imageQr': return <QrCode aria-hidden="true" />;
    case 'imagePalette': return <Palette aria-hidden="true" />;
    case 'color': return <Pipette aria-hidden="true" />;
    case 'json': return <Braces aria-hidden="true" />;
    case 'curl': return <ApiTextIcon />;
    case 'jwt': return <KeyRound aria-hidden="true" />;
    case 'cron': return <CalendarClock aria-hidden="true" />;
    case 'numberBase': return <NumberTextIcon />;
    case 'identifier': return <IdTextIcon />;
    case 'ipCidr': return <IpTextIcon />;
  }
}

export function SmartViewsCard({
  t,
  snapshot,
  native,
  optionsState,
}: Pick<ViewProps, 't' | 'snapshot' | 'native'> & {
  optionsState: OptionsState;
}) {
  const toast = useSettingsToast();
  const baseId = useId();
  const canManage = native && !snapshot.storageError;
  const storageUnavailable = Boolean(snapshot.storageError);
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');

  const smartViews = useMemo(
    () => resolveSmartViews(optionsState.options?.smartViews ?? snapshot.clipboardControls.smartViews),
    [optionsState.options?.smartViews, snapshot.clipboardControls.smartViews],
  );
  const linkPreviewEnabled = (optionsState.options?.linkPreviewEnabled ?? snapshot.clipboardControls.linkPreviewEnabled) !== false;

  const [expandedGroups, setExpandedGroups] = useState<Record<SmartViewsGroupKey, boolean>>({
    docsUtilities: false,
    urls: false,
    imagesColors: false,
    devDebugging: false,
  });

  const inFlightKeysRef = useRef(new Set<SmartViewToggleKey>());
  const [savingKeys, setSavingKeys] = useState<ReadonlySet<SmartViewToggleKey>>(() => new Set());

  const markSaving = (key: SmartViewToggleKey, active: boolean) => {
    if (active) inFlightKeysRef.current.add(key);
    else inFlightKeysRef.current.delete(key);
    setSavingKeys(new Set(inFlightKeysRef.current));
  };

  async function toggleSetting(key: SmartViewToggleKey, enabled: boolean) {
    if (!canManage || inFlightKeysRef.current.has(key)) return;
    markSaving(key, true);
    try {
      if (key === 'linkPreview') {
        await invoke('clipboard_link_preview_set', { enabled });
        optionsState.setOptions((previous) => (previous ? { ...previous, linkPreviewEnabled: enabled } : previous));
      } else {
        const patch: SmartViewsPatch = { [key]: enabled };
        const next = await invoke<SmartViewsOptions>('clipboard_smart_views_set', { patch });
        optionsState.setOptions((previous) => (
          previous ? { ...previous, smartViews: next ?? { ...resolveSmartViews(previous.smartViews), ...patch } } : previous
        ));
      }
    } catch {
      toast.error(t('clipboardSettingsSaveFailed'));
    } finally {
      markSaving(key, false);
    }
  }

  return <section aria-labelledby="appearance-smart-views-heading" data-setting-key="smartViews">
    <div className="settings-section-heading">
      <div className="settings-section-title-wrap">
        <h2 id="appearance-smart-views-heading">{t('smartViewsPage')}</h2>
        <SettingsHelpTip text={t('smartViewsHelpTip')} />
      </div>
    </div>

    <div className="settings-group settings-smart-views-card" data-dimmed={(!canManage) ? 'true' : undefined}>
      {SMART_VIEW_GROUP_ITEMS.map((group) => {
        const groupOn = smartViews[group.id];
        const open = expandedGroups[group.id];
        const headingId = `${baseId}-sv-group-${group.id}`;
        const panelId = `${baseId}-sv-panel-${group.id}`;
        const groupActiveCount = groupOn
          ? group.items.filter((item) => (item.id === 'linkPreview' ? linkPreviewEnabled : smartViews[item.id])).length
          : 0;

        return <div
          key={group.id}
          className="settings-sv-group"
          data-group-card={group.id}
          data-open={open || undefined}
        >
          <div className="settings-sv-group-row">
            <button
              type="button"
              className="settings-sv-group-toggle"
              aria-expanded={open}
              aria-controls={panelId}
              onClick={() => setExpandedGroups((prev) => ({ ...prev, [group.id]: !prev[group.id] }))}
            >
              <ChevronRight className="settings-sv-chevron" data-open={open || undefined} aria-hidden="true" />
              <span id={headingId} className="settings-sv-group-name">{t(group.titleKey)}</span>
            </button>
            <span className="settings-sv-count">{`${groupActiveCount}/${group.items.length}`}</span>
            {canManage ? (
              <input
                type="checkbox"
                className="settings-checkbox"
                aria-labelledby={headingId}
                checked={groupOn}
                aria-disabled={savingKeys.has(group.id) || undefined}
                onChange={(event) => void toggleSetting(group.id, event.target.checked)}
              />
            ) : (
              <span className="settings-badge">{unavailableLabel}</span>
            )}
          </div>

          {open && <div
            id={panelId}
            className="settings-sv-sublist"
            role="group"
            aria-labelledby={headingId}
            data-dimmed={(!canManage || !groupOn) ? 'true' : undefined}
          >
            <div className="settings-sv-sublist-inner">
              {group.items.map((item) => {
                const inputId = `${baseId}-sv-item-${item.id}`;
                const checked = item.id === 'linkPreview' ? linkPreviewEnabled : smartViews[item.id];
                const descText = item.id === 'linkPreview'
                  ? t('clipboardLinkPreviewsSubtitle')
                  : (item.infoTooltipKey ? t(item.infoTooltipKey) : t(item.subtitleKey));
                return <div key={item.id} className="settings-sv-subrow" data-setting-key={item.settingKey}>
                  <span className="settings-sv-subrow-icon" aria-hidden="true">
                    <SmartViewIcon id={item.id} />
                  </span>
                  <div className="settings-sv-subrow-text">
                    <div className="settings-field-label-row">
                      {canManage
                        ? <label className="settings-sv-item-label" htmlFor={inputId}>{t(item.labelKey)}</label>
                        : <span className="settings-sv-item-label">{t(item.labelKey)}</span>}
                      {item.id === 'linkPreview' && (
                        <span className="settings-sv-net-badge">{t('smartViewsOnlineBadge')}</span>
                      )}
                    </div>
                    <span className="settings-sv-subrow-desc">{descText}</span>
                  </div>
                  {canManage ? (
                    <input
                      id={inputId}
                      type="checkbox"
                      className="settings-sv-check"
                      checked={checked}
                      disabled={!groupOn}
                      aria-disabled={savingKeys.has(item.id) || undefined}
                      onChange={(event) => void toggleSetting(item.id, event.target.checked)}
                    />
                  ) : (
                    <span className="settings-badge">{unavailableLabel}</span>
                  )}
                </div>;
              })}
            </div>
          </div>}
        </div>;
      })}
    </div>
  </section>;
}
