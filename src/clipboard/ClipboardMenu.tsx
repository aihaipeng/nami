import type { CSSProperties } from 'react';
import type { Translate } from '../shared/i18n';
import { ClipboardPaste, ExternalLink, FolderOpen, Send } from 'lucide-react';
import { RecordMenu, recordMenuItems, type RecordMenuItem } from '../shared/RecordMenu';
import type { AppSnapshot } from '../shared/contracts';
import { bookmarkColorVar, type BookmarkGroup } from '../shared/bookmarks';
import { clipboardCopyBinding, clipboardPanelShortcuts, isClipboardCopyBindingTaken } from '../shared/clipboardShortcuts';
import { keycapLabels } from '../shared/shortcuts';
import { HistoryIcon } from '../translation/HistoryIcon';
import type { TextOpenTargetKind } from './openTarget';
import type { ClipboardRecord } from './useClipboard';

type Action = 'paste' | 'pastePlain' | 'pastePaths' | 'pasteOcr' | 'copy' | 'translate' | 'openTarget' | 'favorite' | 'pin' | 'note' | 'delete';
type Item = RecordMenuItem & { action: Action };

export function ClipboardMenu({ record, snapshot, x, y, openTargetKind = null, canPaste, canCopy = snapshot.capabilities.clipboardWrite && !snapshot.storageError, canTranslate, translateDisabled = false, canOpenTarget, t, deleteBusy = false, bookmarkGroups = snapshot.bookmarkGroups, onClose, onReturnFocus, onAction }: {
  record: ClipboardRecord; snapshot: AppSnapshot; x: number; y: number; openTargetKind?: TextOpenTargetKind | null; canPaste: boolean; canCopy?: boolean; canTranslate: boolean; translateDisabled?: boolean; canOpenTarget: boolean; t: Translate; deleteBusy?: boolean; bookmarkGroups?: readonly BookmarkGroup[];
  onReturnFocus: (action?: Action) => void; onClose: () => void; onAction: (action: Action) => void;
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
  const assignedGroup = record.bookmarkId ? bookmarkGroups.find((group) => group.id === record.bookmarkId) : undefined;
  const bookmarkIcon = assignedGroup
    ? <span className="clipboard-menu-bookmark-icon" style={{ color: bookmarkColorVar(assignedGroup.color) } as CSSProperties}><HistoryIcon name="bookmark.fill" /></span>
    : <HistoryIcon name="bookmark" />;
  const marks: Item[] = [
    { action: 'favorite', label: t('bookmarkMenuManage'), icon: bookmarkIcon, active: Boolean(assignedGroup) },
    { action: 'pin', label: record.isPinned ? t('clipboardMenuUnpin') : t('clipboardMenuPin'), icon: <HistoryIcon name={record.isPinned ? 'pin.fill' : 'pin'} /> },
    { action: 'note', label: t('recordNote'), icon: <HistoryIcon name="note" />, active: Boolean(record.title) },
  ];
  const remove: Item[] = [{ action: 'delete', label: t('clipboardMenuDelete'), destructive: true, icon: <HistoryIcon name="trash" />, disabled: deleteBusy }];
  const textOpenTarget: Item | null = record.kind === 'text' && openTargetKind ? {
    action: 'openTarget',
    label: openTargetKind === 'file'
      ? t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager')
      : openTargetKind === 'link'
        ? t('clipboardQrOpenLink')
        : t('clipboardOpenEmail'),
    icon: openTargetKind === 'file'
      ? <FolderOpen aria-hidden="true" />
      : openTargetKind === 'link'
        ? <ExternalLink aria-hidden="true" />
        : <Send aria-hidden="true" />,
    disabled: !canOpenTarget,
  } : null;
  const groups: Item[][] = record.kind === 'image' ? [
    [
      paste,
      ...(snapshot.capabilities.imageOcr ? [{ action: 'pasteOcr' as const, label: t('clipboardPasteOcr'), icon: pasteIcon, disabled: !canPaste }] : []),
      ...(record.hasFilePaths ? [{ action: 'pastePaths' as const, label: t('clipboardPastePaths'), icon: pasteIcon, disabled: !canPaste }] : []),
      copy,
    ],
    ...(record.hasFilePaths ? [[{ action: 'openTarget' as const, label: t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager'), icon: <FolderOpen aria-hidden="true" />, disabled: !canOpenTarget }]] : []),
    marks,
    remove,
  ] : record.kind === 'files' ? [
    [paste, { action: 'pastePaths', label: t('clipboardPastePaths'), icon: pasteIcon, disabled: !canPaste }, copy],
    [{ action: 'openTarget', label: t(mac ? 'clipboardRevealFile' : 'clipboardRevealInFileManager'), icon: <FolderOpen aria-hidden="true" />, disabled: !canOpenTarget }],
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
    (itemAction === 'pastePaths' && record.kind === 'files')
    || (itemAction === 'pasteOcr' && record.kind === 'image')
      ? 'pastePlain'
      : itemAction;
  const items = recordMenuItems(groups, mac, t, (itemAction) => {
    if (snapshot.storageError) return null;
    if (itemAction === 'copy') return copyBindingTaken ? null : copyBinding;
    return configured.find(({ action, enabled, globalConflict }) => action === shortcutActionFor(itemAction) && enabled && !globalConflict)?.binding;
  });
  return <RecordMenu x={x} y={y} items={items} mac={mac} label={t('actions')} onClose={onClose} onReturnFocus={(action) => onReturnFocus(action as Action | undefined)} onAction={(action) => onAction(action as Action)} />;
}
