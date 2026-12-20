export function inputWithinLimits(text: string): boolean {
  if (text.length > 100_000) return false;
  let lines = 1;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text.charCodeAt(i);
    if (ch === 13) {
      if (text.charCodeAt(i + 1) === 10) i += 1;
      lines += 1;
    } else if (ch === 10) {
      lines += 1;
    } else {
      continue;
    }
    if (lines > 2_000) return false;
  }
  return true;
}

export const clipboardSamples = [
  { id: 'welcome', text: 'Hello from Nami — synthetic clipboard sample.' },
  { id: 'multiline', text: '第一行 / First line\n\n第三行 / Third line\n' },
  { id: 'unicode', text: '中文、English、emoji 🌊 — 100%_literal' },
] as const;
