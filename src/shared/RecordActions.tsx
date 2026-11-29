// Adapted from EcoPaste ClipboardQuickActions; modified for Nami. See licenses/EcoPaste.txt.
import type { ViewProps } from '../App';
import { useEffect, useRef, type ComponentProps, type ReactNode } from 'react';
import { CircleCheck, ClipboardPaste, ExternalLink, FolderOpen, Mail, Square, Undo2, Volume2 } from 'lucide-react';
import { AnimatePresence, motion, useIsPresent, useReducedMotion } from 'motion/react';
import { HistoryIcon } from '../translation/HistoryIcon';
import { useActionDone } from './useActionDone';

type ActionOutcome = boolean | void | Promise<boolean | void>;
const DETAIL_ACTION_EASE = [0.22, 1, 0.36, 1] as const;

export function RecordActions({ t, favorite, pinned, native, deleteLabel, onOpenTarget, onCopy, onPaste, onSpeak, onUpdate, onTranslate, translateActive = false, onNote, busy = false, deleteBusy = busy, retainDelete = false, allowMarkedDelete = false, detailMode = false, tabIndex, tooltipSide, recordId }: Pick<ViewProps, 't' | 'native'> & {
  favorite: boolean; pinned: boolean; deleteLabel: string;
  onOpenTarget?: { kind: 'file' | 'link' | 'email'; label: string; tooltip?: string; onClick: () => ActionOutcome };
  onCopy?: () => ActionOutcome;
  onPaste?: () => ActionOutcome;
  onSpeak?: { speaking: boolean; label: string; tooltip?: string; disabled?: boolean; onClick: () => void };
  onUpdate: (action: 'favorite' | 'pin' | 'delete') => ActionOutcome;
  onTranslate?: () => ActionOutcome; translateActive?: boolean; onNote?: () => void; busy?: boolean; deleteBusy?: boolean; retainDelete?: boolean; allowMarkedDelete?: boolean; detailMode?: boolean; tabIndex?: number; tooltipSide?: 'top' | 'bottom'; recordId?: string;
}) {
  const { doneKey, run, clear } = useActionDone(recordId);
  const wasTranslateActive = useRef(translateActive);
  useEffect(() => {
    if (wasTranslateActive.current && !translateActive) clear('translate');
    wasTranslateActive.current = translateActive;
  }, [translateActive, clear]);
  const reduceMotion = useReducedMotion();
  const protectedRecord = !allowMarkedDelete && (favorite || pinned);
  const animatedDelete = !retainDelete && !allowMarkedDelete;
  const translateAction = onTranslate ? [{
    id: 'translate',
    key: detailMode && translateActive ? 'translate-back' : 'translate',
    label: detailMode && translateActive ? t('back') : t('translateActionAria'),
    tooltip: detailMode && translateActive ? t('back') : t('translation'),
    description: detailMode && translateActive ? undefined : t('clipboardTranslatePrivacy'),
    ...(detailMode && translateActive ? { customIcon: <Undo2 aria-hidden="true" /> } : { icon: 'languages' as const }),
    disabled: busy,
    onClick: () => {
      if (detailMode) void onTranslate();
      else void run('translate', onTranslate);
    },
  }] : [];
  const leadingActions = [
    ...(onOpenTarget ? [{
      id: 'openTarget',
      label: onOpenTarget.label,
      tooltip: onOpenTarget.tooltip ?? onOpenTarget.label,
      customIcon: onOpenTarget.kind === 'file'
        ? <FolderOpen aria-hidden="true" />
        : onOpenTarget.kind === 'email'
          ? <Mail aria-hidden="true" />
          : <ExternalLink aria-hidden="true" />,
      onClick: () => { void run('openTarget', onOpenTarget.onClick); },
    }] : []),
    ...(onCopy ? [{ id: 'copy', label: t('copy'), tooltip: t('copy'), icon: 'doc.on.doc' as const, onClick: () => { void run('copy', onCopy, { lockWhileDone: true }); } }] : []),
    ...(onPaste ? [{ id: 'paste', label: t('clipboardMenuPaste'), tooltip: t('clipboardMenuPaste'), customIcon: <ClipboardPaste aria-hidden="true" />, onClick: () => { void run('paste', onPaste, { lockWhileDone: true }); } }] : []),
    ...(onSpeak ? [{
      id: 'speak',
      label: onSpeak.speaking ? t('stopSpeaking') : onSpeak.label,
      tooltip: onSpeak.speaking ? t('stopSpeaking') : (onSpeak.tooltip ?? onSpeak.label),
      customIcon: onSpeak.speaking ? <Square className="speech-stop-icon" aria-hidden="true" /> : <Volume2 aria-hidden="true" />,
      pressed: onSpeak.speaking,
      disabled: onSpeak.disabled,
      onClick: onSpeak.onClick,
    }] : []),
    ...(detailMode ? translateAction : []),
  ];
  const trailingActions = [
    ...(!detailMode ? translateAction : []),
    ...(onNote ? [{ id: 'note', label: t('noteActionAria'), tooltip: t('recordNote'), icon: 'note' as const, onClick: onNote }] : []),
    { id: 'favorite', label: favorite ? t('unfavorite') : t('favorite'), tooltip: favorite ? t('unfavorite') : t('favorite'), icon: 'star' as const, pressed: favorite, onClick: () => { void run('favorite', () => onUpdate('favorite'), { animate: !favorite }); } },
    { id: 'pin', label: pinned ? t('unpinRecord') : t('pinRecord'), tooltip: pinned ? t('unpinRecord') : t('pinRecord'), icon: pinned ? 'pin.fill' as const : 'pin' as const, pressed: pinned, onClick: () => { void run('pin', () => onUpdate('pin'), { animate: !pinned }); } },
    ...(!animatedDelete && (!protectedRecord || retainDelete) ? [{ id: 'delete', label: deleteLabel, tooltip: t('clipboardDeleteConfirm'), icon: 'trash' as const, disabled: protectedRecord || deleteBusy, onClick: () => { void onUpdate('delete'); } }] : []),
  ];
  type AnyAction = typeof leadingActions[number] | typeof trailingActions[number];
  const renderButton = (action: AnyAction) => {
    const description = 'description' in action ? action.description : undefined;
    const done = doneKey === action.id;
    const className = [
      'icon-button',
      action.id === 'delete' && 'history-delete',
      action.id === 'favorite' && favorite && 'record-favorite',
      action.id === 'speak' && onSpeak?.speaking && 'speech-active',
      done && 'record-copied',
    ].filter(Boolean).join(' ');
    return <ActionButton className={className} data-tooltip={action.tooltip} data-tooltip-side={tooltipSide} aria-label={action.label} aria-description={description}
      tabIndex={tabIndex} aria-pressed={'pressed' in action ? action.pressed : undefined} disabled={!native || ('disabled' in action && action.disabled)} onClick={action.onClick}>{done ? <CircleCheck className="copy-success" aria-hidden="true" /> : 'customIcon' in action ? action.customIcon : <HistoryIcon name={action.icon} />}</ActionButton>;
  };
  const trailingButtons = trailingActions.map((action) => <span key={'key' in action ? action.key : action.id} className="history-action" data-action={action.id}>{renderButton(action)}</span>);
  return <div className="history-row-actions" role="group" aria-label={t('actions')} onClick={(event) => event.stopPropagation()} onDoubleClick={(event) => event.stopPropagation()} onPointerDown={(event) => event.stopPropagation()} onMouseDown={(event) => {
    event.stopPropagation();
    if ((event.target as HTMLElement).closest('button')) event.preventDefault();
  }}>
    {detailMode
      ? <AnimatePresence initial={false}>
        {leadingActions.map((action) => (
          <AnimatedDetailAction key={'key' in action ? action.key : action.id} actionId={action.id} reduceMotion={reduceMotion}>
            {renderButton(action)}
          </AnimatedDetailAction>
        ))}
      </AnimatePresence>
      : leadingActions.map((action) => <span key={action.id} className="history-action" data-action={action.id}>{renderButton(action)}</span>)}
    {trailingButtons}
    {animatedDelete && <AnimatePresence initial={false}>
      {!protectedRecord && <motion.span key="delete" className="history-action" data-action="delete"
        initial={reduceMotion ? false : { opacity: 0, scale: .9, width: 0, x: 4 }}
        animate={{ opacity: 1, scale: 1, width: 24, x: 0 }}
        exit={reduceMotion ? { opacity: 0, transition: { duration: 0 } } : { opacity: 0, scale: .9, width: 0, x: 4 }}
        transition={{ duration: reduceMotion ? 0 : .16, ease: 'easeOut' }}>{renderButton({ id: 'delete', label: deleteLabel, tooltip: t('clipboardDeleteConfirm'), icon: 'trash' as const, disabled: protectedRecord || deleteBusy, onClick: () => { void onUpdate('delete'); } })}</motion.span>}
    </AnimatePresence>}
  </div>;
}

export function AnimatedDetailAction({
  actionId,
  reduceMotion,
  children,
}: {
  actionId: string;
  reduceMotion: boolean | null;
  children: ReactNode;
}) {
  const present = useIsPresent();
  return <motion.span
    className="history-action"
    data-action={actionId}
    aria-hidden={!present || undefined}
    initial={reduceMotion ? false : { opacity: 0, scale: 0.88, width: 0, marginRight: -1, x: 6 }}
    animate={{ opacity: 1, scale: 1, width: 24, marginRight: 0, x: 0 }}
    exit={reduceMotion
      ? { opacity: 0, transition: { duration: 0 } }
      : { opacity: 0, scale: 0.88, width: 0, marginRight: -1, x: 6, transition: { duration: 0.12, ease: 'easeOut' } }}
    transition={{ duration: reduceMotion ? 0 : 0.16, ease: DETAIL_ACTION_EASE }}>
    {children}
  </motion.span>;
}

function ActionButton(props: ComponentProps<'button'>) {
  const present = useIsPresent();
  return <button {...props} disabled={props.disabled || !present} aria-hidden={!present} inert={!present} tabIndex={present ? props.tabIndex : -1} onClick={present ? props.onClick : undefined} />;
}
