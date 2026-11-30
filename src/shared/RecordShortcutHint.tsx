export function RecordShortcutHint({ keys, separator = ' ', decorative }: {
  keys: readonly string[]; separator?: string; decorative?: boolean;
}) {
  const key = keys.at(-1) ?? '';
  const placeholder = keys.length === 1 && key === '—';
  return <kbd className="record-shortcut-hint" aria-hidden={decorative} data-placeholder={placeholder || undefined}>
    {keys.length > 1 && <span className="record-shortcut-modifiers">
      {keys.slice(0, -1).map((modifier, index) => <span key={`${index}-${modifier}`} className="history-shortcut-keycap" data-single={[...modifier].length === 1 ? 'true' : undefined}>
        {modifier}{separator ? <span className="sr-only">{separator}</span> : null}
      </span>)}
    </span>}
    <span className={placeholder ? 'record-shortcut-key record-shortcut-empty' : 'record-shortcut-key history-shortcut-keycap'} data-single={!placeholder && [...key].length === 1 ? 'true' : undefined}>{key}</span>
  </kbd>;
}
