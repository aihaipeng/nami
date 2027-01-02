import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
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

const ACCORDION_ANIM_MS = 200;

interface AccordionTransition {
  opening: SmartViewsGroupKey | null;
  openingStartH: number;
  closing: SmartViewsGroupKey | null;
  closingStartH: number;
  startScrollTop: number;
}

function prefersReducedMotion(): boolean {
  return typeof window !== 'undefined'
    && typeof window.matchMedia === 'function'
    && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function easeOutQuart(t: number): number {
  const inv = 1 - Math.max(0, Math.min(1, t));
  return 1 - inv * inv * inv * inv;
}

function clearCollapseStyles(el: HTMLElement | null | undefined) {
  if (!el) return;
  el.style.height = '';
  el.style.opacity = '';
  el.style.overflow = '';
}

function computeExpandedScrollTop(
  container: HTMLElement,
  sectionEl: HTMLElement,
  groupEl: HTMLElement,
  baseScrollTop?: number,
): number {
  const viewH = container.clientHeight;
  const maxScroll = Math.max(0, container.scrollHeight - viewH);
  if (viewH <= 0 || maxScroll <= 0) return 0;

  const containerRect = container.getBoundingClientRect();
  const sectionRect = sectionEl.getBoundingClientRect();
  const groupRect = groupEl.getBoundingClientRect();
  const style = window.getComputedStyle(container);
  const padBottom = Number.parseFloat(style.paddingBottom) || 18;
  const topMargin = 8;

  const liveTop = container.scrollTop;
  const sectionTop = sectionRect.top - containerRect.top + liveTop;
  const sectionBottom = sectionRect.bottom - containerRect.top + liveTop;
  const groupTop = groupRect.top - containerRect.top + liveTop;
  const groupBottom = groupRect.bottom - containerRect.top + liveTop;
  const currentTop = Math.max(0, Math.min(maxScroll, baseScrollTop ?? liveTop));

  // Frame the entire Smart Views section whenever it fits in the viewport so the expanded group
  // and sibling group headers stay cleanly visible without clipping.
  if ((sectionBottom - sectionTop) + padBottom + topMargin <= viewH) {
    let target = currentTop;
    if (sectionBottom + padBottom > target + viewH) {
      target = sectionBottom + padBottom - viewH;
    }
    if (sectionTop - topMargin < target) {
      target = sectionTop - topMargin;
    }
    return Math.max(0, Math.min(maxScroll, Math.round(target)));
  }

  // Fallback when the section exceeds viewport height: guarantee the expanded group header
  // and all of its expanded items stay visible inside the viewport.
  let target = currentTop;
  if (groupBottom + padBottom > target + viewH) {
    target = groupBottom + padBottom - viewH;
  }
  if (groupTop - topMargin < target) {
    target = groupTop - topMargin;
  }
  return Math.max(0, Math.min(maxScroll, Math.round(target)));
}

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

  const [expandedGroup, setExpandedGroup] = useState<SmartViewsGroupKey | null>(null);
  const [closingGroup, setClosingGroup] = useState<SmartViewsGroupKey | null>(null);

  const sectionRef = useRef<HTMLElement>(null);
  const groupRefs = useRef<Partial<Record<SmartViewsGroupKey, HTMLDivElement | null>>>({});
  const collapseRefs = useRef<Partial<Record<SmartViewsGroupKey, HTMLDivElement | null>>>({});
  const preExpandScrollTopRef = useRef(0);
  const pendingTransitionRef = useRef<AccordionTransition | null>(null);
  const animRafRef = useRef<number | null>(null);
  const interruptCleanupRef = useRef<(() => void) | null>(null);

  const cancelAnimation = useCallback(() => {
    if (animRafRef.current !== null) {
      window.cancelAnimationFrame(animRafRef.current);
      animRafRef.current = null;
    }
    interruptCleanupRef.current?.();
    interruptCleanupRef.current = null;
  }, []);

  useEffect(() => () => {
    cancelAnimation();
  }, [cancelAnimation]);

  const toggleGroup = useCallback((groupId: SmartViewsGroupKey) => {
    cancelAnimation();
    const container = sectionRef.current?.closest<HTMLElement>('.settings-content') ?? null;
    const prev = expandedGroup;
    const next = prev === groupId ? null : groupId;

    if (prev === null && next !== null && closingGroup === null) {
      preExpandScrollTopRef.current = container?.scrollTop ?? 0;
    }

    const closingCandidate = prev ?? (closingGroup !== next ? closingGroup : null);
    const prevCurrentH = closingCandidate
      ? (collapseRefs.current[closingCandidate]?.getBoundingClientRect().height ?? 0)
      : 0;
    const nextStartH = next ? (collapseRefs.current[next]?.getBoundingClientRect().height ?? 0) : 0;
    const shouldAnimateClose = !prefersReducedMotion() && closingCandidate !== null && prevCurrentH > 0;
    const nextClosing = shouldAnimateClose ? closingCandidate : null;

    pendingTransitionRef.current = {
      opening: next,
      openingStartH: nextStartH,
      closing: nextClosing,
      closingStartH: prevCurrentH,
      startScrollTop: container?.scrollTop ?? 0,
    };

    setExpandedGroup(next);
    setClosingGroup(nextClosing);
  }, [cancelAnimation, closingGroup, expandedGroup]);

  useLayoutEffect(() => {
    const transition = pendingTransitionRef.current;
    if (!transition) return;
    pendingTransitionRef.current = null;

    const container = sectionRef.current?.closest<HTMLElement>('.settings-content') ?? null;
    const sectionEl = sectionRef.current;
    const openingEl = transition.opening ? (collapseRefs.current[transition.opening] ?? null) : null;
    const closingEl = transition.closing ? (collapseRefs.current[transition.closing] ?? null) : null;
    const openingGroupEl = transition.opening ? (groupRefs.current[transition.opening] ?? null) : null;

    clearCollapseStyles(openingEl);
    const openingTargetH = openingEl ? openingEl.scrollHeight : 0;

    let finalScrollTop = transition.startScrollTop;
    if (container) {
      const prevClosingDisplay = closingEl?.style.display;
      if (closingEl) closingEl.style.display = 'none';
      if (sectionEl && openingGroupEl) {
        finalScrollTop = computeExpandedScrollTop(container, sectionEl, openingGroupEl, transition.startScrollTop);
      } else {
        const collapsedMax = Math.max(0, container.scrollHeight - container.clientHeight);
        finalScrollTop = Math.max(0, Math.min(collapsedMax, preExpandScrollTopRef.current));
      }
      if (closingEl) closingEl.style.display = prevClosingDisplay ?? '';
      container.scrollTop = transition.startScrollTop;
    }

    const canAnimate = !prefersReducedMotion() && (openingTargetH > 0 || transition.closingStartH > 0);
    if (!canAnimate) {
      clearCollapseStyles(openingEl);
      if (transition.closing) {
        setClosingGroup((current) => (current === transition.closing ? null : current));
      }
      if (container) {
        const maxNow = Math.max(0, container.scrollHeight - container.clientHeight);
        container.scrollTop = Math.max(0, Math.min(maxNow, finalScrollTop));
      }
      return;
    }

    if (openingEl) {
      openingEl.style.overflow = 'hidden';
      openingEl.style.height = `${transition.openingStartH}px`;
      openingEl.style.opacity = transition.openingStartH > 0
        ? `${Math.min(1, 0.2 + (transition.openingStartH / Math.max(1, openingTargetH)) * 0.8)}`
        : '0';
    }
    if (closingEl) {
      closingEl.style.overflow = 'hidden';
      closingEl.style.height = `${transition.closingStartH}px`;
    }

    let userInterruptedScroll = false;
    const markUserScroll = () => {
      userInterruptedScroll = true;
    };
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Element | null;
      if (target?.closest('.settings-overlay-scrollbar')) {
        userInterruptedScroll = true;
      }
    };
    if (container) {
      container.addEventListener('wheel', markUserScroll, { passive: true });
      container.addEventListener('touchstart', markUserScroll, { passive: true });
      document.addEventListener('pointerdown', onPointerDown, true);
      interruptCleanupRef.current = () => {
        container.removeEventListener('wheel', markUserScroll);
        container.removeEventListener('touchstart', markUserScroll);
        document.removeEventListener('pointerdown', onPointerDown, true);
      };
    }

    const startTime = performance.now();
    const step = (now: number) => {
      const progress = Math.min(1, Math.max(0, (now - startTime) / ACCORDION_ANIM_MS));
      const eased = easeOutQuart(progress);
      if (openingEl) {
        openingEl.style.height = `${transition.openingStartH + (openingTargetH - transition.openingStartH) * eased}px`;
        openingEl.style.opacity = `${Math.min(1, 0.2 + eased * 0.8)}`;
      }
      if (closingEl) {
        closingEl.style.height = `${transition.closingStartH * (1 - eased)}px`;
        closingEl.style.opacity = `${Math.max(0, 1 - progress * 1.5)}`;
      }
      if (container && !userInterruptedScroll) {
        const desired = transition.startScrollTop + (finalScrollTop - transition.startScrollTop) * eased;
        container.scrollTop = Math.max(0, desired);
      }
      if (progress < 1) {
        animRafRef.current = window.requestAnimationFrame(step);
        return;
      }
      animRafRef.current = null;
      interruptCleanupRef.current?.();
      interruptCleanupRef.current = null;
      clearCollapseStyles(openingEl);
      if (closingEl) {
        closingEl.style.height = '0px';
        closingEl.style.opacity = '0';
      }
      if (transition.closing) {
        setClosingGroup((current) => (current === transition.closing ? null : current));
      }
      if (container && !userInterruptedScroll) {
        container.scrollTop = Math.max(0, finalScrollTop);
      }
    };
    animRafRef.current = window.requestAnimationFrame(step);
  }, [expandedGroup, closingGroup]);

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

  return <section ref={sectionRef} aria-labelledby="appearance-smart-views-heading" data-setting-key="smartViews">
    <div className="settings-section-heading">
      <div className="settings-section-title-wrap">
        <h2 id="appearance-smart-views-heading">{t('smartViewsPage')}</h2>
        <SettingsHelpTip text={t('smartViewsHelpTip')} />
      </div>
    </div>

    <div className="settings-group settings-smart-views-card" data-dimmed={(!canManage) ? 'true' : undefined}>
      {SMART_VIEW_GROUP_ITEMS.map((group) => {
        const groupOn = smartViews[group.id];
        const open = expandedGroup === group.id;
        const isClosing = !open && closingGroup === group.id;
        const mounted = open || isClosing;
        const headingId = `${baseId}-sv-group-${group.id}`;
        const panelId = `${baseId}-sv-panel-${group.id}`;
        const groupActiveCount = groupOn
          ? group.items.filter((item) => (item.id === 'linkPreview' ? linkPreviewEnabled : smartViews[item.id])).length
          : 0;

        return <div
          key={group.id}
          ref={(node) => { groupRefs.current[group.id] = node; }}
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
              onClick={() => toggleGroup(group.id)}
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

          {mounted && <div
            ref={(node) => { collapseRefs.current[group.id] = node; }}
            className="settings-sv-sublist-collapse"
            data-closing={isClosing ? 'true' : undefined}
            aria-hidden={isClosing || undefined}
            inert={isClosing || undefined}
          >
            <div
              id={open ? panelId : undefined}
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
            </div>
          </div>}
        </div>;
      })}
    </div>
  </section>;
}
