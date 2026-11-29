// Adapted from EcoPaste NoteContentSwitcher; retains Nami's lazy content loading. See licenses/EcoPaste.txt.
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { motion, useReducedMotion } from 'motion/react';
import { invoke } from '@tauri-apps/api/core';
import { ActivityBeam } from '../shared/ActivityBeam';
import type { Translate } from '../shared/i18n';
import { ClipboardTextPreview } from './ClipboardTextPreview';
import type { ClipboardRecord } from './useClipboard';

const MAX_NOTE_PREVIEW_CACHE = 128;
const MAX_NOTE_PREVIEW_CHARS = 4096;
const notePreviewCache = new Map<string, string>();

function putNotePreview(key: string, text: string) {
  notePreviewCache.delete(key);
  notePreviewCache.set(key, text);
  if (notePreviewCache.size > MAX_NOTE_PREVIEW_CACHE) {
    const oldest = notePreviewCache.keys().next().value;
    if (oldest !== undefined) notePreviewCache.delete(oldest);
  }
}

function truncateNotePreview(text: string): string {
  return text.length > MAX_NOTE_PREVIEW_CHARS ? `${text.slice(0, MAX_NOTE_PREVIEW_CHARS)}…` : text;
}

export function clearNotePreviewCache() {
  notePreviewCache.clear();
}

export function ClipboardNotePreview({ record, revealed, native, media, t }: { record: ClipboardRecord; revealed: boolean; native: boolean; media?: ReactNode; t?: Translate }) {
  const cacheKey = `${record.id}:${record.date}:${record.text}`;
  const [cached, setCached] = useState<{ key: string; text: string } | null>(() => {
    const hit = notePreviewCache.get(cacheKey);
    return hit !== undefined ? { key: cacheKey, text: hit } : null;
  });
  const [failedKey, setFailedKey] = useState<string | null>(null);
  const resolvedText = cached?.key === cacheKey ? cached.text : notePreviewCache.get(cacheKey);
  const ready = record.kind !== 'text' || resolvedText !== undefined || failedKey === cacheKey;
  const expanded = revealed && ready;
  const reduceMotion = useReducedMotion();
  const title = useRef<HTMLSpanElement>(null);
  const content = useRef<HTMLSpanElement>(null);
  const [height, setHeight] = useState<number | 'auto'>('auto');
  const transition = { duration: reduceMotion ? 0 : .18, ease: 'easeOut' } as const;
  useLayoutEffect(() => {
    const node = expanded ? content.current : title.current;
    if (!node) return;
    const measure = () => setHeight(node.getBoundingClientRect().height);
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
      setCached((prev) => (prev?.key === cacheKey && prev.text === hit ? prev : { key: cacheKey, text: hit }));
      setFailedKey(null);
      return;
    }
    let active = true;
    setFailedKey(null);
    void invoke<{ text: string }>('clipboard_record_detail', { recordId: record.id }).then((detail) => {
      if (!active) return;
      const previewText = truncateNotePreview(detail.text);
      putNotePreview(cacheKey, previewText);
      setCached({ key: cacheKey, text: previewText });
    }).catch(() => { if (active) setFailedKey(cacheKey); });
    return () => { active = false; };
  }, [record.id, record.kind, cacheKey, revealed, native]);
  const text = resolvedText ?? '';
  return <motion.span className="clipboard-record-body" data-expanded={expanded} initial={false} animate={{ height }} transition={transition}>
    <motion.span ref={title} className="clipboard-record-title" aria-hidden={expanded} initial={false} animate={{ opacity: expanded ? 0 : 1 }} transition={transition}>{record.title}</motion.span>
    <ActivityBeam label={t ? t('working') : 'Working'} active={revealed && !ready} />
    <motion.span ref={content} className="clipboard-record-content" aria-hidden={!expanded} initial={false} animate={{ opacity: expanded ? 1 : 0 }} transition={transition}><span className="clipboard-record-original">
      {failedKey === cacheKey ? <span role="alert">{t ? t('clipboardNoteLoadError') : 'Could not load content. Hover again to retry.'}</span> : record.kind !== 'text' ? media : <ClipboardTextPreview text={text} className="history-preview history-text-preview" />}
    </span></motion.span>
  </motion.span>;
}
