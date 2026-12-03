// Adapted from EcoPaste NoteContentSwitcher; retains Nami's lazy content loading. See licenses/EcoPaste.txt.
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { motion, useReducedMotion } from 'motion/react';
import { invoke } from '@tauri-apps/api/core';
import { ActivityBeam } from '../shared/ActivityBeam';
import type { Translate } from '../shared/i18n';
import { ClipboardMedia, FilesPreviewContent, FilesPreviewIconSlot, IMAGE_HIBERNATE_MS, useFilesPreview } from './ClipboardMedia';
import {
  ClipboardRowTypeIcon,
  ClipboardTextPreview,
  renderMiddleTruncatedTitle,
  resolveListTextDisplay,
} from './ClipboardTextPreview';
import { formatListTitle, hasAtLeastUnicodeScalars } from './previewText';
import { TEXT_SUMMARY_MAX_CHARS } from './openTarget';
import type { ClipboardRecord } from './useClipboard';

const MAX_NOTE_PREVIEW_CACHE = 128;
const MAX_NOTE_PREVIEW_CHARS = 4096;
const notePreviewCache = new Map<string, string>();
let notePreviewVersion = 0;
const notePreviewListeners = new Set<() => void>();

function notifyNotePreviewCache() {
  notePreviewVersion += 1;
  for (const listener of notePreviewListeners) listener();
}

function subscribeNotePreviewCache(listener: () => void) {
  notePreviewListeners.add(listener);
  return () => { notePreviewListeners.delete(listener); };
}

function getNotePreviewVersion() {
  return notePreviewVersion;
}

function putNotePreview(key: string, text: string) {
  notePreviewCache.delete(key);
  notePreviewCache.set(key, text);
  if (notePreviewCache.size > MAX_NOTE_PREVIEW_CACHE) {
    const oldest = notePreviewCache.keys().next().value;
    if (oldest !== undefined) notePreviewCache.delete(oldest);
  }
}

function truncateNotePreview(text: string): string {
  if (text.length <= MAX_NOTE_PREVIEW_CHARS) return text;
  let end = MAX_NOTE_PREVIEW_CHARS;
  const lastCode = text.charCodeAt(end - 1);
  if (lastCode >= 0xd800 && lastCode <= 0xdbff) end -= 1;
  return `${text.slice(0, end)}…`;
}

export function invalidateNotePreview(recordId: string) {
  const prefix = `${recordId}:`;
  let removed = false;
  for (const key of [...notePreviewCache.keys()]) {
    if (key.startsWith(prefix)) {
      notePreviewCache.delete(key);
      removed = true;
    }
  }
  if (removed) notifyNotePreviewCache();
}

export function clearNotePreviewCache() {
  if (notePreviewCache.size === 0) return;
  notePreviewCache.clear();
  notifyNotePreviewCache();
}

export const ClipboardNotePreview = memo(function ClipboardNotePreview({
  record,
  revealed,
  native,
  active = true,
  mediaActive = active,
  linkPreviewEnabled = true,
  imageHeight,
  media,
  t,
}: {
  record: ClipboardRecord;
  revealed: boolean;
  native: boolean;
  active?: boolean;
  mediaActive?: boolean;
  linkPreviewEnabled?: boolean;
  imageHeight?: number;
  media?: ReactNode;
  t?: Translate;
}) {
  const summaryDisplay = useMemo(
    () => (record.kind === 'text'
      ? resolveListTextDisplay(record.text, record.textSubtype, hasAtLeastUnicodeScalars(record.text, TEXT_SUMMARY_MAX_CHARS))
      : null),
    [record.kind, record.text, record.textSubtype],
  );
  const cacheVersion = useSyncExternalStore(subscribeNotePreviewCache, getNotePreviewVersion, getNotePreviewVersion);
  const cacheKey = `${record.id}:${record.date}:${record.text}`;
  const stateKey = `${cacheVersion}:${cacheKey}`;
  const [cached, setCached] = useState<{ key: string; text: string } | null>(() => {
    const hit = notePreviewCache.get(cacheKey);
    return hit !== undefined ? { key: stateKey, text: hit } : null;
  });
  const [failedKey, setFailedKey] = useState<string | null>(null);
  const [revealedImageRecordId, setRevealedImageRecordId] = useState<string | null>(() => (revealed ? record.id : null));
  useEffect(() => {
    if (revealed && record.kind === 'image') {
      setRevealedImageRecordId(record.id);
      return;
    }
    if (mediaActive || revealedImageRecordId !== record.id) return;
    const timer = window.setTimeout(() => setRevealedImageRecordId(null), IMAGE_HIBERNATE_MS);
    return () => window.clearTimeout(timer);
  }, [revealed, mediaActive, record.id, record.kind, revealedImageRecordId]);
  const resolvedText = !native && record.kind === 'text'
    ? truncateNotePreview(record.text)
    : (cached?.key === stateKey ? cached.text : notePreviewCache.get(cacheKey));
  const ready = record.kind !== 'text' || resolvedText !== undefined || failedKey === stateKey;
  const expanded = revealed && ready;
  const reduceMotion = useReducedMotion();
  const title = useRef<HTMLSpanElement>(null);
  const content = useRef<HTMLSpanElement>(null);
  const [height, setHeight] = useState<number | 'auto'>('auto');
  const transition = { duration: reduceMotion ? 0 : .18, ease: 'easeOut' } as const;
  useLayoutEffect(() => {
    const node = expanded ? content.current : title.current;
    if (!node) return;
    const measure = () => {
      const next = node.getBoundingClientRect().height;
      if (next > 0) setHeight(next);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [expanded]);
  useEffect(() => {
    if (!revealed) { setFailedKey(null); return; }
    if (!native || record.kind !== 'text') return;
    const hit = notePreviewCache.get(cacheKey);
    if (hit !== undefined) {
      setCached((prev) => (prev?.key === stateKey && prev.text === hit ? prev : { key: stateKey, text: hit }));
      setFailedKey(null);
      return;
    }
    let active = true;
    setFailedKey(null);
    void invoke<{ text: string }>('clipboard_record_detail', { recordId: record.id }).then((detail) => {
      if (!active) return;
      const previewText = truncateNotePreview(detail.text);
      putNotePreview(cacheKey, previewText);
      setCached({ key: stateKey, text: previewText });
    }).catch(() => { if (active) setFailedKey(stateKey); });
    return () => { active = false; };
  }, [record.id, record.kind, cacheKey, stateKey, revealed, native]);
  const text = resolvedText ?? '';
  const useSharedFiles = record.kind === 'files' && !media;
  const filesPreview = useFilesPreview(record, native, mediaActive, useSharedFiles);
  const shouldMountMedia = record.kind === 'files' || revealed || revealedImageRecordId === record.id;
  const resolvedMedia = record.kind !== 'text'
    ? (media ?? (useSharedFiles
      ? <span className="clipboard-media">
        <FilesPreviewContent
          recordId={record.id}
          preview={filesPreview.preview}
          failed={filesPreview.failed}
          native={native}
          active={mediaActive}
          visible={filesPreview.visible}
          thumbFailed={filesPreview.thumbFailed}
          onThumbError={filesPreview.markThumbFailed}
          t={t}
        />
      </span>
      : shouldMountMedia ? <ClipboardMedia record={record} native={native} active={mediaActive} maxDisplayHeight={imageHeight} t={t} /> : null))
    : null;
  return <span ref={useSharedFiles ? filesPreview.element : undefined} className="clipboard-record-body" data-expanded={expanded} style={height === 'auto' ? undefined : { height }}>
    <motion.span ref={title} className="clipboard-record-title" aria-hidden={expanded} initial={false} animate={{ opacity: expanded ? 0 : 1 }} transition={transition}>
      <span className="clipboard-row-entry">
        {useSharedFiles
          ? <FilesPreviewIconSlot
            recordId={record.id}
            preview={filesPreview.preview}
            native={native}
            active={mediaActive}
            visible={filesPreview.visible}
            thumbFailed={filesPreview.thumbFailed}
            onThumbError={filesPreview.markThumbFailed}
            fallback={<ClipboardRowTypeIcon kind="files" />}
          />
          : <ClipboardRowTypeIcon
            kind={record.kind}
            match={summaryDisplay?.match}
            textSubtype={record.textSubtype}
            linkHost={summaryDisplay?.linkParts?.canonicalHost}
            linkHttpPreviewable={summaryDisplay?.linkParts?.httpPreviewable}
            native={native}
            active={active}
            linkPreviewEnabled={linkPreviewEnabled}
          />}
        <span className="clipboard-row-entry-text">{renderMiddleTruncatedTitle(formatListTitle(record.title ?? ''))}</span>
      </span>
    </motion.span>
    <ActivityBeam label={t ? t('working') : 'Working'} active={revealed && !ready} />
    <motion.span ref={content} className="clipboard-record-content" aria-hidden={!expanded} initial={false} animate={{ opacity: expanded ? 1 : 0, clipPath: expanded ? 'inset(0 0 0% 0)' : 'inset(0 0 100% 0)' }} transition={transition}><span className="clipboard-record-original">
      {failedKey === stateKey ? <span role="alert">{t ? t('clipboardNoteLoadError') : 'Could not load content. Hover again to retry.'}</span> : record.kind !== 'text' ? resolvedMedia : <ClipboardTextPreview text={text} className="history-preview history-text-preview" />}
    </span></motion.span>
  </span>;
});
