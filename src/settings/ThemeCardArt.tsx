import { memo, useId } from 'react';
import type { ThemeId } from '../shared/contracts';

const THEME_CARD_INK: Record<string, { light: string; dark: string }> = {
  lunar: { light: '#1C1E22', dark: '#E8EBF0' },
  nebula: { light: '#3D1E8C', dark: '#DCD5FF' },
  sakura: { light: '#8F2248', dark: '#F7C8D8' },
  dune: { light: '#783D09', dark: '#F2C585' },
};

export function themeCardInkColor(id: ThemeId, isDark: boolean): string {
  const pair = THEME_CARD_INK[id] ?? THEME_CARD_INK.lunar;
  return isDark ? pair.dark : pair.light;
}

export const ThemeCardArt = memo(function ThemeCardArt({ id, isDark }: { id: ThemeId; isDark: boolean }) {
  const reactId = useId();
  const uid = `${reactId.replace(/:/g, '')}-${id}-${isDark ? 'd' : 'l'}`;

  if (id === 'lunar') {
    const bg = isDark ? '#181A1F' : '#F2F0EC';
    const tint = isDark ? '#2B2E36' : '#DFDCD5';
    const mist = isDark ? '#3D424D' : '#C9C5BC';
    const arc = isDark ? 'rgba(232,235,240,0.22)' : 'rgba(28,30,34,0.14)';
    const arc2 = isDark ? 'rgba(232,235,240,0.10)' : 'rgba(28,30,34,0.06)';
    return (
      <div className="theme-card-art" aria-hidden="true">
        <svg viewBox="0 0 160 100" preserveAspectRatio="xMidYMid slice">
          <defs>
            <linearGradient id={`bg-${uid}`} x1="0" y1="0" x2="1" y2="1">
              <stop offset="0%" stopColor={bg} />
              <stop offset="100%" stopColor={tint} />
            </linearGradient>
            <radialGradient id={`m-${uid}`} cx="0.78" cy="0.22" r="0.62">
              <stop offset="0%" stopColor={mist} stopOpacity={isDark ? 0.45 : 0.38} />
              <stop offset="100%" stopColor={bg} stopOpacity={0} />
            </radialGradient>
          </defs>
          <rect width="160" height="100" fill={`url(#bg-${uid})`} />
          <rect width="160" height="100" fill={`url(#m-${uid})`} />
          <circle cx="128" cy="22" r="38" fill="none" stroke={arc} strokeWidth="0.9" />
          <circle cx="128" cy="22" r="56" fill="none" stroke={arc2} strokeWidth="0.7" />
          <path d="M-8,86 Q56,64 118,88 T172,78 L172,108 L-8,108 Z" fill={mist} fillOpacity={isDark ? 0.26 : 0.28} />
        </svg>
      </div>
    );
  }

  if (id === 'nebula') {
    const bg = isDark ? '#14102E' : '#F3EFFA';
    const bg2 = isDark ? '#1E1644' : '#E3DBF4';
    const r1 = isDark ? '#6D4AE8' : '#A992F2';
    const r2 = isDark ? '#4B3A9E' : '#C8B8F7';
    const line = isDark ? 'rgba(220,213,255,0.20)' : 'rgba(61,30,140,0.12)';
    return (
      <div className="theme-card-art" aria-hidden="true">
        <svg viewBox="0 0 160 100" preserveAspectRatio="xMidYMid slice">
          <defs>
            <linearGradient id={`bg-${uid}`} x1="0" y1="0" x2="1" y2="1">
              <stop offset="0%" stopColor={bg} />
              <stop offset="100%" stopColor={bg2} />
            </linearGradient>
            <radialGradient id={`g1-${uid}`} cx="0.20" cy="0.24" r="0.52">
              <stop offset="0%" stopColor={r1} stopOpacity={isDark ? 0.42 : 0.32} />
              <stop offset="100%" stopColor={r1} stopOpacity={0} />
            </radialGradient>
            <radialGradient id={`g2-${uid}`} cx="0.82" cy="0.78" r="0.54">
              <stop offset="0%" stopColor={r2} stopOpacity={isDark ? 0.38 : 0.48} />
              <stop offset="100%" stopColor={r2} stopOpacity={0} />
            </radialGradient>
          </defs>
          <rect width="160" height="100" fill={`url(#bg-${uid})`} />
          <rect width="160" height="100" fill={`url(#g1-${uid})`} />
          <rect width="160" height="100" fill={`url(#g2-${uid})`} />
          <path d="M-12,72 C34,50 96,92 174,36" fill="none" stroke={line} strokeWidth="0.85" />
          <path d="M-12,84 C44,64 102,98 174,48" fill="none" stroke={line} strokeOpacity="0.55" strokeWidth="0.65" />
        </svg>
      </div>
    );
  }

  if (id === 'sakura') {
    const bg = isDark ? '#24121B' : '#FAF0F3';
    const bg2 = isDark ? '#321724' : '#F2DCE3';
    const p1 = isDark ? '#8C3B5B' : '#E8B0C4';
    const p2 = isDark ? '#5C253B' : '#F0C9D7';
    const line = isDark ? 'rgba(247,200,216,0.18)' : 'rgba(143,34,72,0.11)';
    return (
      <div className="theme-card-art" aria-hidden="true">
        <svg viewBox="0 0 160 100" preserveAspectRatio="xMidYMid slice">
          <defs>
            <linearGradient id={`bg-${uid}`} x1="0" y1="0" x2="1" y2="1">
              <stop offset="0%" stopColor={bg} />
              <stop offset="100%" stopColor={bg2} />
            </linearGradient>
            <radialGradient id={`g1-${uid}`} cx="0.85" cy="0.20" r="0.46">
              <stop offset="0%" stopColor={p1} stopOpacity={isDark ? 0.38 : 0.40} />
              <stop offset="100%" stopColor={p1} stopOpacity={0} />
            </radialGradient>
            <radialGradient id={`g2-${uid}`} cx="0.12" cy="0.86" r="0.52">
              <stop offset="0%" stopColor={p2} stopOpacity={isDark ? 0.48 : 0.56} />
              <stop offset="100%" stopColor={p2} stopOpacity={0} />
            </radialGradient>
          </defs>
          <rect width="160" height="100" fill={`url(#bg-${uid})`} />
          <rect width="160" height="100" fill={`url(#g1-${uid})`} />
          <rect width="160" height="100" fill={`url(#g2-${uid})`} />
          <path d="M98,-8 C114,24 134,36 168,38" fill="none" stroke={line} strokeWidth="0.85" />
          <path d="M-8,66 C26,64 46,82 62,108" fill="none" stroke={line} strokeWidth="0.75" />
          <path d="M126,18 C134,10 144,12 146,20 C138,24 130,24 126,18 Z" fill={p1} fillOpacity={isDark ? 0.34 : 0.42} />
        </svg>
      </div>
    );
  }

  // dune
  const bg = isDark ? '#21170E' : '#F6EFE6';
  const bg2 = isDark ? '#302011' : '#EADBC8';
  const ridge1 = isDark ? '#54351A' : '#DFC4A3';
  const ridge2 = isDark ? '#3E2712' : '#CEAD87';
  const rim = isDark ? 'rgba(242,197,133,0.22)' : 'rgba(120,61,9,0.14)';
  return (
    <div className="theme-card-art" aria-hidden="true">
      <svg viewBox="0 0 160 100" preserveAspectRatio="xMidYMid slice">
        <defs>
          <linearGradient id={`bg-${uid}`} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor={bg} />
            <stop offset="100%" stopColor={bg2} />
          </linearGradient>
        </defs>
        <rect width="160" height="100" fill={`url(#bg-${uid})`} />
        <circle cx="34" cy="24" r="14" fill={rim} fillOpacity={isDark ? 0.55 : 0.65} />
        <path d="M-6,74 C36,54 78,66 118,52 C140,44 156,48 168,54 L168,108 L-6,108 Z" fill={ridge1} fillOpacity={isDark ? 0.52 : 0.46} />
        <path d="M-6,84 C44,70 96,86 168,66 L168,108 L-6,108 Z" fill={ridge2} fillOpacity={isDark ? 0.58 : 0.36} />
        <path d="M-6,74 C36,54 78,66 118,52 C140,44 156,48 168,54" fill="none" stroke={rim} strokeWidth="0.75" />
      </svg>
    </div>
  );
});
