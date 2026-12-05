import type { CSSProperties } from 'react';
import noteIcon from '../assets/history/reference/note.svg?url';
import bookmarkIcon from '../assets/history/reference/bookmark.svg?url';
import bookmarkFillIcon from '../assets/history/reference/bookmark-fill.svg?url';
import bookmarkOffIcon from '../assets/history/reference/bookmark-off.svg?url';

const symbols = import.meta.glob<string>('../assets/history/*.png', { eager: true, query: '?url', import: 'default' });
type HistorySymbol = 'note' | 'bookmark' | 'bookmark.fill' | 'bookmark.slash' | 'keyboard' | 'clock' | 'list.bullet' | 'pin' | 'pin.fill' | 'languages' | 'doc.on.doc' | 'trash' | 'magnifyingglass' | 'xmark.circle.fill' | 'chevron.left' | 'chevron.right' | 'text' | 'image' | 'files';
const reference: Partial<Record<HistorySymbol, string>> = {
  text: 'reference-text',
  image: 'reference-image',
  files: 'reference-file',
  clock: 'reference-clock',
  keyboard: 'reference-keyboard',
  'list.bullet': 'reference-list',
  trash: 'reference-trash',
  magnifyingglass: 'reference-search',
  'xmark.circle.fill': 'reference-clear',
  languages: 'reference-languages',
  'doc.on.doc': 'reference-copy',
  pin: 'reference-pin',
  'pin.fill': 'reference-pin-filled',
};

const svgIcons: Partial<Record<HistorySymbol, string>> = {
  note: noteIcon,
  bookmark: bookmarkIcon,
  'bookmark.fill': bookmarkFillIcon,
  'bookmark.slash': bookmarkOffIcon,
};

export function HistoryIcon({ name }: { name: HistorySymbol }) {
  const url = svgIcons[name] ?? symbols[`../assets/history/${reference[name] ?? name}.png`];
  return <span className="history-symbol" data-symbol={name} aria-hidden="true"
    style={{ '--symbol-url': `url("${url}")` } as CSSProperties} />;
}
