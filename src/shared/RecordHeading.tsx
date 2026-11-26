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

export const RecordHeading = memo(function RecordHeading({ date: value, label, sourceApp, quickPasteHint }: {
  date: string;
  label: string;
  quickPasteHint?: string;
  sourceApp?: { name: string; iconDataUrl?: string | null } | null;
}) {
  const [iconFailed, setIconFailed] = useState(false);
  useEffect(() => { setIconFailed(false); }, [sourceApp?.iconDataUrl]);
  const date = new Date(value);
  const two = (part: number) => String(part).padStart(2, '0');
  const time = `${date.toDateString() === todayKey() ? '' : `${two(date.getMonth() + 1)}-${two(date.getDate())} `}${two(date.getHours())}:${two(date.getMinutes())}`;
  const name = sourceApp?.name ?? 'Nami';
  return <span className="history-row-heading">
    {quickPasteHint !== undefined
      ? <span className="history-origin clipboard-quick-paste-hint" role="img" aria-label={name} title={name}><span aria-hidden="true">{quickPasteHint}</span></span>
      : sourceApp?.iconDataUrl && !iconFailed
      ? <img className="history-origin" src={sourceApp.iconDataUrl} decoding="async" alt={name} title={name} onError={() => setIconFailed(true)} />
      : <span className="history-origin history-symbol" role="img" aria-label={name} title={name} style={{ '--symbol-url': `url("${fallbackIcon}")`, borderRadius: 0 } as CSSProperties} />}
    <span className="history-languages" title={label}>{label}</span>
    <time dateTime={value}>{time}</time>
  </span>;
});
