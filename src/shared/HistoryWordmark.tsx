import type { CSSProperties } from 'react';
import wordmark from '../assets/history/reference/toolbar-nami-wordmark.svg?no-inline';

export function HistoryWordmark() {
  return <span className="history-wordmark history-wordmark-art" role="img" aria-label="Nami" data-tauri-drag-region
    style={{ '--wordmark-url': `url("${wordmark}")`, width: 48, height: 20 } as CSSProperties} />;
}
