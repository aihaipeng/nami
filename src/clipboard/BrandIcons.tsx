import { memo } from 'react';

export type BuiltinBrandId = 'github' | 'x' | 'linear' | 'hackernews' | 'youtube';

export function isBuiltinBrandBadge(brand: BuiltinBrandId): boolean {
  return brand === 'x' || brand === 'hackernews' || brand === 'youtube';
}

export function resolveBuiltinBrand(canonicalHost: string | null): BuiltinBrandId | null {
  if (!canonicalHost) return null;
  if (canonicalHost === 'github.com' || canonicalHost.endsWith('.github.com')) return 'github';
  if (
    canonicalHost === 'x.com'
    || canonicalHost === 'www.x.com'
    || canonicalHost === 'twitter.com'
    || canonicalHost === 'www.twitter.com'
    || canonicalHost === 'mobile.twitter.com'
  ) {
    return 'x';
  }
  if (canonicalHost === 'linear.app' || canonicalHost.endsWith('.linear.app')) return 'linear';
  if (canonicalHost === 'news.ycombinator.com') return 'hackernews';
  if (
    canonicalHost === 'youtube.com'
    || canonicalHost === 'www.youtube.com'
    || canonicalHost === 'm.youtube.com'
    || canonicalHost === 'youtu.be'
  ) {
    return 'youtube';
  }
  return null;
}

export const BuiltinBrandIcon = memo(function BuiltinBrandIcon({ brand }: { brand: BuiltinBrandId }) {
  if (brand === 'github') {
    return (
      <svg className="clipboard-brand-svg clipboard-brand-mono" data-brand="github" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
        <path d="M12 1.5C6.2 1.5 1.5 6.2 1.5 12c0 4.64 3.01 8.58 7.18 9.97.52.1.72-.23.72-.5 0-.25-.01-1.08-.01-1.96-2.92.63-3.54-1.24-3.54-1.24-.48-1.21-1.17-1.53-1.17-1.53-.95-.65.07-.64.07-.64 1.06.07 1.61 1.08 1.61 1.08.94 1.6 2.46 1.14 3.06.87.09-.68.37-1.14.67-1.4-2.33-.26-4.78-1.17-4.78-5.19 0-1.15.41-2.08 1.08-2.82-.11-.26-.47-1.33.1-2.78 0 0 .88-.28 2.89 1.08a10.1 10.1 0 0 1 2.63-.35c.89 0 1.79.12 2.63.35 2.01-1.36 2.89-1.08 2.89-1.08.57 1.45.21 2.52.1 2.78.67.74 1.08 1.67 1.08 2.82 0 4.03-2.46 4.92-4.8 5.18.38.32.71.97.71 1.95 0 1.41-.01 2.54-.01 2.89 0 .28.19.61.72.5A10.51 10.51 0 0 0 22.5 12C22.5 6.2 17.8 1.5 12 1.5Z" />
      </svg>
    );
  }
  if (brand === 'x') {
    return (
      <svg className="clipboard-brand-svg clipboard-brand-badge" data-brand="x" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <rect width="24" height="24" rx="6" fill="#0B0B0D" />
        <path
          d="M16.99 5.5h2.45l-5.36 6.12 6.3 8.38h-4.93l-3.86-5.05-4.42 5.05H4.71l5.73-6.55L4.4 5.5h5.06l3.49 4.62L16.99 5.5Zm-.86 13.03h1.36L8.75 6.89H7.29l8.84 11.64Z"
          fill="#FFFFFF"
        />
      </svg>
    );
  }
  if (brand === 'linear') {
    return (
      <svg className="clipboard-brand-svg clipboard-brand-mono" data-brand="linear" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
        <path d="M2.62 13.86a9.55 9.55 0 0 0 7.52 7.52l-7.52-7.52Zm-.31-2.55 10.38 10.38c.61-.08 1.2-.22 1.77-.42L2.73 9.54c-.2.57-.34 1.16-.42 1.77Zm1.04-3.77 13.11 13.11c.51-.27.99-.59 1.44-.95L4.3 6.1c-.36.45-.68.93-.95 1.44Zm2.03-2.59 13.67 13.67c.35-.44.66-.92.92-1.42L6.8 4.03c-.5.26-.98.57-1.42.92Zm3.18-1.69L20.74 15.44a9.57 9.57 0 0 0-12.18-12.18Z" />
      </svg>
    );
  }
  if (brand === 'hackernews') {
    return (
      <svg className="clipboard-brand-svg clipboard-brand-badge" data-brand="hackernews" viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <rect width="24" height="24" rx="6" fill="#FF6600" />
        <path d="M7.4 6.5h2.2l2.4 5.05 2.4-5.05h2.2l-3.65 7.25v4.25h-1.9v-4.25L7.4 6.5Z" fill="#FFFFFF" />
      </svg>
    );
  }
  return (
    <svg className="clipboard-brand-svg clipboard-brand-badge" data-brand="youtube" viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <rect width="24" height="24" rx="6" fill="#FF0000" />
      <path d="M10 8.5v7l6-3.5-6-3.5Z" fill="#FFFFFF" />
    </svg>
  );
});
