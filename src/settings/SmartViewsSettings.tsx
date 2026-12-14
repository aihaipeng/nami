import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import {
  Braces,
  CalendarClock,
  Clock,
  FileImage,
  FileText,
  Info,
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
  Base64TextIcon,
  IdTextIcon,
  IpTextIcon,
  MarkdownTextIcon,
  MathTextIcon,
  NumberTextIcon,
  SvgTextIcon,
  WebUrlIcon,
} from '../clipboard/TextKindIcons';
import {
  resolveSmartViews,
  SMART_VIEW_GROUP_ITEMS,
  type SmartViewsItemKey,
  type SmartViewsOptions,
  type SmartViewsPatch,
  type SmartViewToggleKey,
} from '../shared/smartViews';
import { useClipboardOptions } from './ClipboardOptions';
import { SettingsField, SettingsWarningBanner } from './SettingsField';
import { useSettingsToast } from './SettingsToast';

const SMART_VIEW_ITEM_ICONS: Readonly<Record<SmartViewsItemKey | 'linkPreview', ReactNode>> = {
  markdown: <MarkdownTextIcon />,
  table: <Table2 aria-hidden="true" />,
  filePreview: <FileText aria-hidden="true" />,
  dateTime: <Clock aria-hidden="true" />,
  math: <MathTextIcon />,
  linkPreview: <WebUrlIcon />,
  urlParams: <Link aria-hidden="true" />,
  imageFilePreview: <FileImage aria-hidden="true" />,
  inlineImage: <SvgTextIcon />,
  imageQr: <QrCode aria-hidden="true" />,
  imagePalette: <Palette aria-hidden="true" />,
  color: <Pipette aria-hidden="true" />,
  json: <Braces aria-hidden="true" />,
  curl: <ApiTextIcon />,
  decoded: <Base64TextIcon />,
  jwt: <KeyRound aria-hidden="true" />,
  cron: <CalendarClock aria-hidden="true" />,
  numberBase: <NumberTextIcon />,
  identifier: <IdTextIcon />,
  ipCidr: <IpTextIcon />,
};

function InfoTooltipTrigger({ text }: { text: string }) {
  const triggerRef = useRef<HTMLButtonElement>(null);
  const tooltipRef = useRef<HTMLDivElement>(null);
  const tooltipId = useId();
  const [open, setOpen] = useState(false);
  const [coords, setCoords] = useState<{ top: number; left: number; ready: boolean }>({
    top: 0,
    left: 0,
    ready: false,
  });

  useLayoutEffect(() => {
    if (!open || !triggerRef.current || !tooltipRef.current) return;
    const rect = triggerRef.current.getBoundingClientRect();
    const tipRect = tooltipRef.current.getBoundingClientRect();
    const margin = 8;
    let top = rect.top - tipRect.height - 6;
    if (top < margin) {
      top = rect.bottom + 6;
    }
    let left = rect.left + rect.width / 2 - tipRect.width / 2;
    left = Math.max(margin, Math.min(window.innerWidth - tipRect.width - margin, left));
    setCoords({ top: Math.round(top), left: Math.round(left), ready: true });
  }, [open, text]);

  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false);
    };
    window.addEventListener('scroll', close, true);
    window.addEventListener('resize', close);
    document.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('scroll', close, true);
      window.removeEventListener('resize', close);
      document.removeEventListener('keydown', onKeyDown);
    };
  }, [open]);

  const show = () => {
    setCoords({ top: 0, left: 0, ready: false });
    setOpen(true);
  };

  const hide = () => {
    setOpen(false);
  };

  return <>
    <button
      ref={triggerRef}
      type="button"
      className="settings-info-trigger"
      aria-label={text}
      aria-describedby={open ? tooltipId : undefined}
      onMouseEnter={show}
      onMouseLeave={hide}
      onFocus={show}
      onBlur={hide}
    >
      <Info aria-hidden="true" />
    </button>
    {open && typeof document !== 'undefined' && createPortal(
      <div
        ref={tooltipRef}
        id={tooltipId}
        role="tooltip"
        className="settings-info-tooltip"
        data-visible={coords.ready ? 'true' : 'false'}
        style={{ top: `${coords.top}px`, left: `${coords.left}px` }}
      >
        {text}
      </div>,
      document.body,
    )}
  </>;
}

export function SmartViewsSettings({
  t,
  snapshot,
  native,
  activity,
}: Pick<ViewProps, 't' | 'snapshot' | 'native'> & Partial<Pick<ViewProps, 'activity'>>) {
  const toast = useSettingsToast();
  const baseId = useId();
  const canManage = native && !snapshot.storageError;
  const optionsState = useClipboardOptions(canManage, activity);
  const storageUnavailable = Boolean(snapshot.storageError);
  const unavailableLabel = t(storageUnavailable ? 'storageUnavailable' : 'platformUnavailable');

  const smartViews = useMemo(
    () => resolveSmartViews(optionsState.options?.smartViews ?? snapshot.clipboardControls.smartViews),
    [optionsState.options?.smartViews, snapshot.clipboardControls.smartViews],
  );
  const linkPreviewEnabled = (optionsState.options?.linkPreviewEnabled ?? snapshot.clipboardControls.linkPreviewEnabled) !== false;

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

  return <div className="settings-sections clipboard-settings smart-views-settings">
    {optionsState.loadError && <SettingsWarningBanner
      role="alert"
      standalone
      message={t('clipboardSettingsLoadFailed')}
      action={<button type="button" className="settings-action" onClick={optionsState.retry}>{t('retry')}</button>}
    />}

    {SMART_VIEW_GROUP_ITEMS.map((group) => {
      const headingId = `${baseId}-heading-${group.id}`;
      const groupOn = smartViews[group.id];
      return <section key={group.id} aria-labelledby={headingId}>
        <div className="settings-section-heading clipboard-section-heading">
          <h2 id={headingId}>{t(group.titleKey)}</h2>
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
        <div
          className="settings-group"
          data-group-card={group.id}
          data-dimmed={(!canManage || !groupOn) ? 'true' : undefined}
        >
          {group.items.map((item) => {
            const inputId = `${baseId}-toggle-${item.id}`;
            const subtitleId = `${baseId}-subtitle-${item.id}`;
            const checked = item.id === 'linkPreview' ? linkPreviewEnabled : smartViews[item.id];
            const infoText = item.infoTooltipKey ? t(item.infoTooltipKey) : undefined;
            return <div key={item.id} className="settings-search-row" data-setting-key={item.settingKey}>
              <SettingsField
                icon={SMART_VIEW_ITEM_ICONS[item.id]}
                htmlFor={canManage ? inputId : undefined}
                label={t(item.labelKey)}
                status={infoText ? <InfoTooltipTrigger text={infoText} /> : undefined}
                subtitle={t(item.subtitleKey)}
                subtitleId={subtitleId}
              >
                {canManage ? (
                  <input
                    id={inputId}
                    type="checkbox"
                    className="settings-checkbox"
                    aria-describedby={subtitleId}
                    checked={checked}
                    aria-disabled={savingKeys.has(item.id) || undefined}
                    onChange={(event) => void toggleSetting(item.id, event.target.checked)}
                  />
                ) : (
                  <span className="settings-badge">{unavailableLabel}</span>
                )}
              </SettingsField>
            </div>;
          })}
        </div>
      </section>;
    })}
  </div>;
}
