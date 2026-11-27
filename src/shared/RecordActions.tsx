// Adapted from EcoPaste ClipboardQuickActions; modified for Nami. See licenses/EcoPaste.txt.
import type { ViewProps } from '../App';
import { useEffect, useRef, type ComponentProps } from 'react';
import { CircleCheck, ClipboardPaste, ExternalLink, FolderOpen, ScanQrCode, Undo2 } from 'lucide-react';
import { AnimatePresence, motion, useIsPresent, useReducedMotion } from 'motion/react';
import { HistoryIcon } from '../translation/HistoryIcon';
import { useActionDone } from './useActionDone';

type ActionOutcome = boolean | void | Promise<boolean | void>;

export function RecordActions({ t, favorite, pinned, native, deleteLabel, onOpenTarget, onCopy, onPaste, onQrCode, onUpdate, onTranslate, translateActive = false, onOcr, ocrActive = false, onNote, busy = false, deleteBusy = busy, retainDelete = false, allowMarkedDelete = false, detailMode = false, tabIndex, tooltipSide, recordId }: Pick<ViewProps, 't' | 'native'> & {
  favorite: boolean; pinned: boolean; deleteLabel: string;
  onOpenTarget?: { kind: 'file' | 'link' | 'email'; label: string; tooltip?: string; onClick: () => ActionOutcome };
  onCopy?: () => ActionOutcome;
  onPaste?: () => ActionOutcome;
  onQrCode?: { active: boolean; label: string; onClick: () => ActionOutcome };
  onUpdate: (action: 'favorite' | 'pin' | 'delete') => ActionOutcome;
  onTranslate?: () => ActionOutcome; translateActive?: boolean; onOcr?: () => ActionOutcome; ocrActive?: boolean; onNote?: () => void; busy?: boolean; deleteBusy?: boolean; retainDelete?: boolean; allowMarkedDelete?: boolean; detailMode?: boolean; tabIndex?: number; tooltipSide?: 'top' | 'bottom'; recordId?: string;
}) {
  const { doneKey, run, clear } = useActionDone(recordId);
  const wasTranslateActive = useRef(translateActive);
  const wasOcrActive = useRef(ocrActive);
  useEffect(() => {
    if (wasTranslateActive.current && !translateActive) clear('translate');
    wasTranslateActive.current = translateActive;
  }, [translateActive, clear]);
  useEffect(() => {
    if (wasOcrActive.current && !ocrActive) clear('ocr');
    wasOcrActive.current = ocrActive;
  }, [ocrActive, clear]);
  const reduceMotion = useReducedMotion();
  const protectedRecord = !allowMarkedDelete && (favorite || pinned);
  const animatedDelete = !retainDelete && !allowMarkedDelete;
  const ocrBackFirst = Boolean(onOcr && detailMode && ocrActive);
  const ocrAction = onOcr ? {
    id: 'ocr',
    label: detailMode && ocrActive ? t('back') : t('extractTextAria'),
    tooltip: detailMode && ocrActive ? t('back') : t('extractText'),
    description: detailMode && ocrActive ? undefined : t('clipboardOcrPrivacy'),
    ...(detailMode && ocrActive ? { customIcon: <Undo2 aria-hidden="true" /> } : { icon: 'ocr' as const }),
    disabled: busy,
    onClick: () => {
      if (detailMode) void onOcr();
      else void run('ocr', onOcr);
    },
  } : null;
  const staticActions = [
    ...(ocrBackFirst && ocrAction ? [ocrAction] : []),
    ...(onOpenTarget ? [{ id: 'openTarget', label: onOpenTarget.label, tooltip: onOpenTarget.tooltip ?? onOpenTarget.label, customIcon: onOpenTarget.kind === 'file' ? <FolderOpen aria-hidden="true" /> : <ExternalLink aria-hidden="true" />, onClick: () => { void run('openTarget', onOpenTarget.onClick); } }] : []),
    ...(onCopy ? [{ id: 'copy', label: t('copy'), tooltip: t('copy'), icon: 'doc.on.doc' as const, onClick: () => { void run('copy', onCopy, { lockWhileDone: true }); } }] : []),
    ...(onPaste ? [{ id: 'paste', label: t('clipboardMenuPaste'), tooltip: t('clipboardMenuPaste'), customIcon: <ClipboardPaste aria-hidden="true" />, onClick: () => { void run('paste', onPaste, { lockWhileDone: true }); } }] : []),
    ...(onQrCode ? [{
      id: 'qrcode',
      label: onQrCode.active ? t('back') : onQrCode.label,
      tooltip: onQrCode.active ? t('back') : onQrCode.label,
      customIcon: onQrCode.active ? <Undo2 aria-hidden="true" /> : <ScanQrCode aria-hidden="true" />,
      onClick: () => { void onQrCode.onClick(); },
    }] : []),
    ...(onTranslate ? [{
      id: 'translate',
      label: detailMode && translateActive ? t('back') : t('translateActionAria'),
      tooltip: detailMode && translateActive ? t('back') : t('translation'),
      description: detailMode && translateActive ? undefined : t('clipboardTranslatePrivacy'),
      ...(detailMode && translateActive ? { customIcon: <Undo2 aria-hidden="true" /> } : { icon: 'languages' as const }),
      disabled: busy,
      onClick: () => {
        if (detailMode) void onTranslate();
        else void run('translate', onTranslate);
      },
    }] : []),
    ...(!ocrBackFirst && ocrAction ? [ocrAction] : []),
    ...(onNote ? [{ id: 'note', label: t('noteActionAria'), tooltip: t('recordNote'), icon: 'note' as const, onClick: onNote }] : []),
    { id: 'favorite', label: favorite ? t('unfavorite') : t('favorite'), tooltip: favorite ? t('unfavorite') : t('favorite'), icon: 'star' as const, pressed: favorite, onClick: () => { void run('favorite', () => onUpdate('favorite'), { animate: !favorite }); } },
    { id: 'pin', label: pinned ? t('unpinRecord') : t('pinRecord'), tooltip: pinned ? t('unpinRecord') : t('pinRecord'), icon: pinned ? 'pin.fill' as const : 'pin' as const, pressed: pinned, onClick: () => { void run('pin', () => onUpdate('pin'), { animate: !pinned }); } },
    ...(!animatedDelete && (!protectedRecord || retainDelete) ? [{ id: 'delete', label: deleteLabel, tooltip: t('clipboardDeleteConfirm'), icon: 'trash' as const, disabled: protectedRecord || deleteBusy, onClick: () => { void onUpdate('delete'); } }] : []),
  ];
  const renderButton = (action: typeof staticActions[number]) => {
    const description = 'description' in action ? action.description : undefined;
    const done = doneKey === action.id;
    const className = [
      'icon-button',
      action.id === 'delete' && 'history-delete',
      action.id === 'favorite' && favorite && 'record-favorite',
      done && 'record-copied',
    ].filter(Boolean).join(' ');
    return <ActionButton className={className} data-tooltip={action.tooltip} data-tooltip-side={tooltipSide} aria-label={action.label} aria-description={description}
      tabIndex={tabIndex} aria-pressed={'pressed' in action ? action.pressed : undefined} disabled={!native || ('disabled' in action && action.disabled)} onClick={action.onClick}>{done ? <CircleCheck className="copy-success" aria-hidden="true" /> : 'customIcon' in action ? action.customIcon : <HistoryIcon name={action.icon} />}</ActionButton>;
  };
  const buttons = staticActions.map((action) => <span key={action.id} className="history-action" data-action={action.id}>{renderButton(action)}</span>);
  return <div className="history-row-actions" role="group" aria-label={t('actions')} onClick={(event) => event.stopPropagation()} onDoubleClick={(event) => event.stopPropagation()} onPointerDown={(event) => event.stopPropagation()} onMouseDown={(event) => {
    event.stopPropagation();
    if ((event.target as HTMLElement).closest('button')) event.preventDefault();
  }}>
    {buttons}
    {animatedDelete && <AnimatePresence initial={false}>
      {!protectedRecord && <motion.span key="delete" className="history-action" data-action="delete"
        initial={reduceMotion ? false : { opacity: 0, scale: .9, width: 0, x: 4 }}
        animate={{ opacity: 1, scale: 1, width: 24, x: 0 }}
        exit={reduceMotion ? { opacity: 0, transition: { duration: 0 } } : { opacity: 0, scale: .9, width: 0, x: 4 }}
        transition={{ duration: reduceMotion ? 0 : .16, ease: 'easeOut' }}>{renderButton({ id: 'delete', label: deleteLabel, tooltip: t('clipboardDeleteConfirm'), icon: 'trash' as const, disabled: protectedRecord || deleteBusy, onClick: () => { void onUpdate('delete'); } })}</motion.span>}
    </AnimatePresence>}
  </div>;
}

function ActionButton(props: ComponentProps<'button'>) {
  const present = useIsPresent();
  return <button {...props} disabled={props.disabled || !present} aria-hidden={!present} inert={!present} tabIndex={present ? props.tabIndex : -1} onClick={present ? props.onClick : undefined} />;
}
