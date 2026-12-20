import { memo, useEffect, useState, type CSSProperties } from 'react';
import fallbackIcon from '../assets/history/reference-nami.png';

let cachedTodayKey = '';
let cachedTodayAt = 0;

function todayKey(): string {
  const now = Date.now();
  if (!cachedTodayKey || now - cachedTodayAt >= 30_000) {
    cachedTodayKey = new Date(now).toDateString();
    cachedTodayAt = now;
  }
  return cachedTodayKey;
}

export const RecordHeading = memo(function RecordHeading({ date: value, label, sourceApp, decorativeIcon = false }: {
  date: string;
  label: string;
  sourceApp?: { name: string; iconDataUrl?: string | null } | null;
  decorativeIcon?: boolean;
}) {
  const [iconFailed, setIconFailed] = useState(false);
  useEffect(() => { setIconFailed(false); }, [sourceApp?.iconDataUrl]);
  const date = new Date(value);
  const two = (part: number) => String(part).padStart(2, '0');
  const time = `${date.toDateString() === todayKey() ? '' : `${two(date.getMonth() + 1)}-${two(date.getDate())} `}${two(date.getHours())}:${two(date.getMinutes())}`;
  const name = sourceApp?.name ?? '';
  return <span className="history-row-heading">
    {sourceApp?.iconDataUrl && !iconFailed
      ? <img className="history-origin" src={sourceApp.iconDataUrl} decoding="async" alt={decorativeIcon ? '' : name} aria-hidden={decorativeIcon || undefined} onError={() => setIconFailed(true)} />
      : sourceApp
        ? <span className="history-origin history-symbol" role={decorativeIcon ? undefined : 'img'} aria-label={decorativeIcon ? undefined : name} aria-hidden={decorativeIcon || undefined} style={{ '--symbol-url': `url("${fallbackIcon}")`, borderRadius: 0 } as CSSProperties} />
        : null}
    <span className="history-languages">{label}</span>
    <time dateTime={value}>{time}</time>
  </span>;
});
