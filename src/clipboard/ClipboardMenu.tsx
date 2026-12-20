import type { CSSProperties } from 'react';
import type { Translate } from '../shared/i18n';
import { ClipboardPaste, Send } from 'lucide-react';
import { OpenExternalIcon } from '../shared/OpenExternalIcon';
import { RecordMenu, recordMenuItems, type RecordMenuItem } from '../shared/RecordMenu';
import type { AppSnapshot } from '../shared/contracts';
import { bookmarkColorVar, resolveRecordBookmarkIds, type BookmarkGroup } from '../shared/bookmarks';
import { BookmarkTagIcon } from '../shared/BookmarkTagIcon';
import { clipboardCopyBinding, clipboardPanelShortcuts, isClipboardCopyBindingTaken } from '../shared/clipboardShortcuts';
import { keycapLabels } from '../shared/shortcuts';
import { HistoryIcon } from '../translation/HistoryIcon';
import type { TextOpenTargetKind } from './openTarget';
import type { ClipboardRecord } from './useClipboard';

type Action = 'paste' | 'pastePlain' | 'pastePaths' | 'copy' | 'translate' | 'openTarget' | 'favorite' | 'pin' | 'note' | 'delete';
type Item = RecordMenuItem & { action: Action };

function isMultiFileRecord(record: ClipboardRecord): boolean {
  if (record.kind !== 'files') return false;
  const trimmed = record.text.trim();
  if (trimmed.startsWith('[')) {
    try {
      const parsed = JSON.parse(trimmed);
      if (Array.isArray(parsed)) return parsed.length > 1;
    } catch {
      // Fall through to line count for plain newline-separated paths.
    }
  }
  return trimmed.split(/\r?\n/).filter((line) => line.trim().length > 0).length > 1;
}

export function ClipboardMenu({ record, snapshot, x, y, openTargetKind = null, canPaste, canCopy = snapshot.capabilities.clipboardWrite && !snapshot.storageError, canTranslate, translateDisabled = false, canOpenTarget, t, deleteBusy = false, bookmarkGroups = snapshot.bookmarkGroups, onClose, onReturnFocus, onAction }: {
  record: ClipboardRecord; snapshot: AppSnapshot; x: number; y: number; openTargetKind?: TextOpenTargetKind | null; canPaste: boolean; canCopy?: boolean; canTranslate: boolean; translateDisabled?: boolean; canOpenTarget: boolean; t: Translate; deleteBusy?: boolean; bookmarkGroups?: readonly BookmarkGroup[];
  onReturnFocus: (action?: Action) => void; onClose: () => void; onAction: (action: Action, pointer?: { x: number; y: number }) => void;
}) {
  const mac = snapshot.capabilities.platform === 'macos';
  const pasteIcon = <ClipboardPaste aria-hidden="true" />;
  const paste: Item = {
    action: 'paste', label: t('clipboardMenuPaste'), icon: pasteIcon, disabled: !canPaste,
    keyHint: canPaste && !snapshot.storageError ? keycapLabels({ code: 'Enter', modifiers: [] }, mac, t)[0] : undefined,
  };
  const copy: Item = {
    action: 'copy', label: t('copy'), icon: <HistoryIcon name="doc.on.doc" />, disabled: !canCopy,
  };
  const assignedGroups = resolveRecordBookmarkIds(record, bookmarkGroups)
    .map((id) => bookmarkGroups.find((group) => group.id === id))
    .filter((group): group is BookmarkGroup => group !== undefined);
  const bookmarkIcon = assignedGroups.length >= 2
    ? <span className="clipboard-menu-bookmark-icon"><BookmarkTagIcon colors={assignedGroups.map((group) => group.color)} size={14} /></span>
    : assignedGroups.length === 1
      ? <span className="clipboard-menu-bookmark-icon" style={{ color: bookmarkColorVar(assignedGroups[0].color) } as CSSProperties}><HistoryIcon name="bookmark.fill" /></span>
      : <HistoryIcon name="bookmark" />;
  const marks: Item[] = [
    { action: 'favorite', label: bookmarkGroups.length === 1 && assignedGroups.length === 1 ? t('unfavorite') : t('bookmarkMenuManage'), icon: bookmarkIcon, active: assignedGroups.length > 0 },
    { action: 'pin', label: record.isPinned ? t('clipboardMenuUnpin') : t('clipboardMenuPin'), icon: <HistoryIcon name={record.isPinned ? 'pin.fill' : 'pin'} /> },
    { action: 'note', label: t('recordNote'), icon: <HistoryIcon name="note" />, active: Boolean(record.title) },
  ];
  const remove: Item[] = [{ action: 'delete', label: t('clipboardMenuDelete'), destructive: true, icon: <HistoryIcon name="trash" />, disabled: deleteBusy }];
  const fileOpenItem: Item = {
    action: 'openTarget',
    label: t('clipboardOpenFile'),
    icon: <OpenExternalIcon />,
    disabled: !canOpenTarget,
  };
  const textOpenTarget: Item | null = record.kind === 'text' && openTargetKind ? {
    action: 'openTarget',
    label: openTargetKind === 'file'
      ? t('clipboardOpenFile')
      : openTargetKind === 'link'
        ? t('clipboardQrOpenLink')
        : t('clipboardOpenEmail'),
    icon: openTargetKind === 'email'
      ? <Send aria-hidden="true" />
      : <OpenExternalIcon />,
    disabled: !canOpenTarget,
  } : null;
  const pastePathsLabel = isMultiFileRecord(record) ? t('clipboardPastePathsPlural') : t('clipboardPastePaths');
  const groups: Item[][] = record.kind === 'image' ? [
    [
      paste,
      ...(record.hasFilePaths ? [{ action: 'pastePaths' as const, label: pastePathsLabel, icon: pasteIcon, disabled: !canPaste }] : []),
      copy,
    ],
    ...(record.hasFilePaths ? [[fileOpenItem]] : []),
    marks,
    remove,
  ] : record.kind === 'files' ? [
    [paste, { action: 'pastePaths', label: pastePathsLabel, icon: pasteIcon, disabled: !canPaste }, copy],
    [fileOpenItem],
    marks, remove,
  ] : [
    [paste, { action: 'pastePlain', label: t('clipboardPastePlain'), icon: pasteIcon, disabled: !canPaste }, copy],
    [
      ...(textOpenTarget ? [textOpenTarget] : []),
      ...(canTranslate ? [{ action: 'translate' as const, label: t('translation'), description: t('clipboardTranslatePrivacy'), icon: <HistoryIcon name="languages" />, disabled: translateDisabled }] : []),
    ],
    marks, remove,
  ];
  const configured = clipboardPanelShortcuts(snapshot);
  const copyBinding = clipboardCopyBinding(snapshot.capabilities.primaryModifier);
  const copyBindingTaken = isClipboardCopyBindingTaken(configured, snapshot);
  const shortcutActionFor = (itemAction: string) =>
    itemAction === 'pastePaths' && (record.kind === 'files' || (record.kind === 'image' && record.hasFilePaths))
      ? 'pastePlain'
      : itemAction;
  const items = recordMenuItems(groups, mac, t, (itemAction) => {
    if (snapshot.storageError) return null;
    if (itemAction === 'copy') return copyBindingTaken ? null : copyBinding;
    return configured.find(({ action, enabled, globalConflict }) => action === shortcutActionFor(itemAction) && enabled && !globalConflict)?.binding;
  });
  return <RecordMenu x={x} y={y} items={items} mac={mac} label={t('actions')} onClose={onClose} onReturnFocus={(action) => onReturnFocus(action as Action | undefined)} onAction={(action, pointer) => onAction(action as Action, pointer)} />;
}
