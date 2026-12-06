// Adapted from EcoPaste ClipboardQuickActions; modified for Nami. See licenses/EcoPaste.txt.
import type { ViewProps } from '../App';
import { useEffect, useRef, useState, type ComponentProps, type CSSProperties, type ReactNode } from 'react';
import { CircleCheck, ClipboardPaste, ExternalLink, Eye, FolderOpen, Send, Undo2 } from 'lucide-react';
import { HistoryIcon } from '../translation/HistoryIcon';
import { useActionDone } from './useActionDone';
import { useReducedMotion } from './useReducedMotion';

type ActionOutcome = boolean | void | Promise<boolean | void>;
const DELETE_EXIT_MS = 160;

export function RecordActions({ t, favorite, pinned, noted = false, native, deleteLabel, onOpenTarget, onPreview, onCopy, onPaste, onUpdate, onTranslate, translateActive = false, onNote, busy = false, deleteBusy = busy, retainDelete = false, allowMarkedDelete = false, showBookmark = true, bookmarkColor, bookmarkOpensDialog = false, detailMode = false, tabIndex, recordId, doneSignal = null }: Pick<ViewProps, 't' | 'native'> & {
  favorite: boolean; pinned: boolean; noted?: boolean; deleteLabel: string;
  onOpenTarget?: { kind: 'file' | 'link' | 'email'; label: string; onClick: () => ActionOutcome };
  onPreview?: { active: boolean; label: string; backLabel: string; onClick: () => void };
  onCopy?: () => ActionOutcome;
  onPaste?: () => ActionOutcome;
  onUpdate: (action: 'favorite' | 'pin' | 'delete') => ActionOutcome;
  onTranslate?: () => ActionOutcome; translateActive?: boolean; onNote?: () => void; busy?: boolean; deleteBusy?: boolean; retainDelete?: boolean; allowMarkedDelete?: boolean; showBookmark?: boolean; bookmarkColor?: string; bookmarkOpensDialog?: boolean; detailMode?: boolean; tabIndex?: number; recordId?: string;
  doneSignal?: { key: string; seq: number; announcement?: string } | null;
}) {
  const { doneKey, announcement, run, clear, markDone } = useActionDone(recordId);
  const lastDoneSignal = useRef(0);
  useEffect(() => {
    if (!doneSignal || doneSignal.seq <= lastDoneSignal.current) return;
    lastDoneSignal.current = doneSignal.seq;
    markDone(doneSignal.key, doneSignal.announcement ? { announcement: doneSignal.announcement } : undefined);
  }, [doneSignal, markDone]);
  const wasTranslateActive = useRef(translateActive);
  useEffect(() => {
    if (wasTranslateActive.current && !translateActive) clear('translate');
    wasTranslateActive.current = translateActive;
  }, [translateActive, clear]);
  const [detailMounted, setDetailMounted] = useState(false);
  useEffect(() => {
    if (detailMode) setDetailMounted(true);
  }, [detailMode]);
  const reduceMotion = useReducedMotion();
  const protectedRecord = !allowMarkedDelete && (favorite || pinned);
  const animatedDelete = !retainDelete && !allowMarkedDelete;
  const [deleteState, setDeleteState] = useState<{
    recordId: string | undefined;
    presence: 'visible' | 'exiting' | 'gone';
    entered: boolean;
  }>(() => ({
    recordId,
    presence: !animatedDelete || protectedRecord ? 'gone' : 'visible',
    entered: false,
  }));
  let deletePresence = deleteState.presence;
  let deleteEntered = deleteState.entered;
  if (deleteState.recordId !== recordId) {
    deletePresence = !animatedDelete || protectedRecord ? 'gone' : 'visible';
    deleteEntered = false;
    setDeleteState({ recordId, presence: deletePresence, entered: false });
  } else if (animatedDelete) {
    if (!protectedRecord && deleteState.presence !== 'visible') {
      deletePresence = 'visible';
      deleteEntered = !reduceMotion;
      setDeleteState({ recordId, presence: 'visible', entered: !reduceMotion });
    } else if (protectedRecord && deleteState.presence === 'visible') {
      deletePresence = reduceMotion ? 'gone' : 'exiting';
      deleteEntered = false;
      setDeleteState({ recordId, presence: deletePresence, entered: false });
    }
  } else if (deleteState.presence !== 'gone') {
    deletePresence = 'gone';
    deleteEntered = false;
    setDeleteState({ recordId, presence: 'gone', entered: false });
  }
  useEffect(() => {
    if (deletePresence !== 'exiting') return;
    const timer = window.setTimeout(() => {
      setDeleteState((current) => (current.presence === 'exiting' ? { ...current, presence: 'gone', entered: false } : current));
    }, DELETE_EXIT_MS);
    return () => window.clearTimeout(timer);
  }, [deletePresence]);
  const translateAction = onTranslate ? [{
    id: 'translate',
    key: detailMode && translateActive ? 'translate-back' : 'translate',
    label: detailMode && translateActive ? t('back') : t('translateActionAria'),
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
      customIcon: onOpenTarget.kind === 'file'
        ? <FolderOpen aria-hidden="true" />
        : onOpenTarget.kind === 'email'
          ? <Send aria-hidden="true" />
          : <ExternalLink aria-hidden="true" />,
      onClick: () => { void run('openTarget', onOpenTarget.onClick); },
    }] : []),
    ...(onPreview ? [{
      id: 'preview',
      label: onPreview.active ? onPreview.backLabel : onPreview.label,
      customIcon: onPreview.active ? <Undo2 aria-hidden="true" /> : <Eye aria-hidden="true" />,
      pressed: onPreview.active,
      onClick: onPreview.onClick,
    }] : []),
    ...(onPaste ? [{ id: 'paste', label: t('clipboardMenuPaste'), customIcon: <ClipboardPaste aria-hidden="true" />, onClick: () => { void run('paste', onPaste, { lockWhileDone: true, announcement: t('pastedToApp') }); } }] : []),
    ...(detailMode ? translateAction : []),
  ];
  const trailingActions = [
    ...(!detailMode ? translateAction : []),
    ...(onCopy ? [{ id: 'copy', label: t('copy'), icon: 'doc.on.doc' as const, onClick: () => { void run('copy', onCopy, { lockWhileDone: true, announcement: t('copiedToClipboard') }); } }] : []),
    ...(onNote ? [{ id: 'note', label: t('noteActionAria'), icon: 'note' as const, onClick: onNote }] : []),
    ...(showBookmark ? [{ id: 'favorite', label: t('bookmarkMenuManage'), icon: favorite ? 'bookmark.fill' as const : 'bookmark' as const, ...(bookmarkOpensDialog ? { haspopup: 'dialog' as const } : { pressed: favorite }), onClick: () => { void run('favorite', () => onUpdate('favorite'), { animate: !favorite, announcement: favorite ? t('unfavorite') : t('favorite') }); } }] : []),
    { id: 'pin', label: pinned ? t('unpinRecord') : t('pinRecord'), icon: pinned ? 'pin.fill' as const : 'pin' as const, pressed: pinned, onClick: () => { void run('pin', () => onUpdate('pin'), { animate: !pinned, announcement: pinned ? t('unpinRecord') : t('pinRecord') }); } },
    ...(!animatedDelete && (!protectedRecord || retainDelete) ? [{ id: 'delete', label: deleteLabel, icon: 'trash' as const, disabled: protectedRecord || deleteBusy, onClick: () => { void onUpdate('delete'); } }] : []),
  ];
  type AnyAction = typeof leadingActions[number] | typeof trailingActions[number];
  const renderButton = (action: AnyAction) => {
    const description = 'description' in action ? action.description : undefined;
    const done = doneKey === action.id;
    const className = [
      'icon-button',
      action.id === 'delete' && 'history-delete',
      action.id === 'favorite' && favorite && 'record-favorite',
      action.id === 'note' && noted && 'record-noted',
      done && 'record-copied',
    ].filter(Boolean).join(' ');
    const style = action.id === 'favorite' && favorite && bookmarkColor
      ? ({ '--action-bookmark-color': bookmarkColor } as CSSProperties)
      : undefined;
    return <ActionButton className={className} style={style} aria-label={action.label} aria-description={description}
      tabIndex={tabIndex} aria-pressed={'pressed' in action ? action.pressed : undefined} aria-haspopup={'haspopup' in action ? action.haspopup : undefined} disabled={!native || ('disabled' in action && action.disabled)} onClick={action.onClick}>{done ? <CircleCheck className="copy-success" aria-hidden="true" /> : 'customIcon' in action ? action.customIcon : <HistoryIcon name={action.icon} />}</ActionButton>;
  };
  const trailingButtons = trailingActions.map((action) => <span key={'key' in action ? action.key : action.id} className="history-action" data-action={action.id}>{renderButton(action)}</span>);
  return <div className="history-row-actions" role="group" aria-label={t('actions')} data-tauri-drag-region="false" onClick={(event) => event.stopPropagation()} onDoubleClick={(event) => event.stopPropagation()} onPointerDown={(event) => event.stopPropagation()} onMouseDown={(event) => {
    event.stopPropagation();
    if ((event.target as HTMLElement).closest('button')) event.preventDefault();
  }}>
    {detailMode
      ? leadingActions.map((action) => (
        <AnimatedDetailAction key={'key' in action ? action.key : action.id} actionId={action.id} reduceMotion={!(detailMounted && !reduceMotion)}>
          {renderButton(action)}
        </AnimatedDetailAction>
      ))
      : leadingActions.map((action) => <span key={action.id} className="history-action" data-action={action.id}>{renderButton(action)}</span>)}
    {trailingButtons}
    {animatedDelete && deletePresence !== 'gone' && <span
      key="delete"
      className="history-action"
      data-action="delete"
      data-animated={deletePresence === 'visible' && deleteEntered ? 'true' : undefined}
      data-exiting={deletePresence === 'exiting' ? 'true' : undefined}
      aria-hidden={deletePresence === 'exiting' || undefined}>
      <ActionButton
        className="icon-button history-delete"
        aria-label={deleteLabel}
        tabIndex={deletePresence === 'exiting' ? -1 : tabIndex}
        disabled={!native || protectedRecord || deleteBusy || deletePresence === 'exiting'}
        aria-hidden={deletePresence === 'exiting' ? true : undefined}
        inert={deletePresence === 'exiting' || undefined}
        onClick={deletePresence === 'exiting' ? undefined : () => { void onUpdate('delete'); }}>
        <HistoryIcon name="trash" />
      </ActionButton>
    </span>}
    <span className="sr-only" aria-live="polite" aria-atomic="true">{announcement}</span>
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
  return <span
    className="history-action"
    data-action={actionId}
    data-animated={reduceMotion ? undefined : 'true'}>
    {children}
  </span>;
}

function ActionButton(props: ComponentProps<'button'>) {
  return <button {...props} />;
}
