import { useId } from 'react';
import { HistoryIcon } from '../translation/HistoryIcon';
import { bookmarkColorVar, type BookmarkColorId } from './bookmarks';

const TAG_PATH = 'M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42zM7.5 6a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3z';

const MULTI_TAG_GRADIENT_STOPS: ReadonlyArray<{ offset: string; color: BookmarkColorId }> = [
  { offset: '0%', color: 'azure' },
  { offset: '34%', color: 'violet' },
  { offset: '68%', color: 'magenta' },
  { offset: '100%', color: 'coral' },
];

export function BookmarkTagIcon({
  colors,
  size = 14,
}: {
  colors: readonly BookmarkColorId[];
  size?: number;
}) {
  const rawId = useId();
  const gradientId = `bm-grad-${rawId.replace(/[^a-zA-Z0-9_-]/g, '')}`;
  if (colors.length === 0) return <HistoryIcon name="bookmark" />;
  if (colors.length === 1) return <HistoryIcon name="bookmark.fill" />;
  return (
    <svg
      className="bookmark-gradient-icon"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={gradientId} x1="12%" y1="12%" x2="88%" y2="88%">
          {MULTI_TAG_GRADIENT_STOPS.map((stop) => (
            <stop key={stop.offset} offset={stop.offset} stopColor={bookmarkColorVar(stop.color)} />
          ))}
        </linearGradient>
      </defs>
      <path fillRule="evenodd" clipRule="evenodd" d={TAG_PATH} fill={`url(#${gradientId})`} />
    </svg>
  );
}
