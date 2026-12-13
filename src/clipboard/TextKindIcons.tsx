import type { SVGProps } from 'react';

type IconProps = Omit<SVGProps<SVGSVGElement>, 'children'>;

const BASE_SVG_PROPS = {
  xmlns: 'http://www.w3.org/2000/svg',
  viewBox: '0 0 24 24',
  width: 24,
  height: 24,
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 1.75,
  strokeLinecap: 'round' as const,
  strokeLinejoin: 'round' as const,
  'aria-hidden': true as const,
};

const WIDE_SVG_PROPS = {
  ...BASE_SVG_PROPS,
  strokeWidth: 1.5,
};

function wideClassName(className?: string): string {
  return className ? `${className} clipboard-row-icon-svg-wide` : 'clipboard-row-icon-svg-wide';
}

export function MarkdownTextIcon({ className }: IconProps) {
  return (
    <svg {...BASE_SVG_PROPS} className={className}>
      <path d="M1.5 18.5v-13L7 12.5l5.5-7v13" />
      <path d="M19 5.5v13" />
      <path d="m15.5 15 3.5 3.5 3.5-3.5" />
    </svg>
  );
}

export function MathTextIcon({ className }: IconProps) {
  return (
    <svg {...BASE_SVG_PROPS} className={className}>
      <path d="M6.5 3.5v6" />
      <path d="M3.5 6.5h6" />
      <path d="M14.5 6.5h6" />
      <path d="m4.3 15.3 4.4 4.4" />
      <path d="m8.7 15.3-4.4 4.4" />
      <path d="M14.5 17.5h6" />
      <circle cx="17.5" cy="14.3" r=".95" fill="currentColor" stroke="none" />
      <circle cx="17.5" cy="20.7" r=".95" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function IpTextIcon({ className }: IconProps) {
  return (
    <svg {...BASE_SVG_PROPS} className={className}>
      <path d="M4.5 6h4" />
      <path d="M6.5 6v12" />
      <path d="M4.5 18h4" />
      <path d="M12.25 18V6h3.75a3.25 3.25 0 0 1 0 6.5h-3.75" />
    </svg>
  );
}

export function IdTextIcon({ className }: IconProps) {
  return (
    <svg {...BASE_SVG_PROPS} className={className}>
      <path d="M4.5 6h4" />
      <path d="M6.5 6v12" />
      <path d="M4.5 18h4" />
      <path d="M12 6h2.5a5 6 0 0 1 0 12H12Z" />
    </svg>
  );
}

export function NumberTextIcon({ className }: IconProps) {
  return (
    <svg {...BASE_SVG_PROPS} className={className}>
      <rect x="3.5" y="6" width="7" height="12" rx="3.5" />
      <path d="m14 10 6.5 8" />
      <path d="m20.5 10-6.5 8" />
    </svg>
  );
}

export function FilePathTextIcon({ className, ...props }: IconProps) {
  return (
    <svg {...BASE_SVG_PROPS} {...props} className={className}>
      <path d="M3 12.5c1-2.4 2.8-2.4 4 0s3 2.4 4 0" />
      <path d="M14.5 18 20.5 6" />
    </svg>
  );
}

export function WebUrlIcon({ className, ...props }: IconProps) {
  return (
    <svg {...WIDE_SVG_PROPS} data-icon="web-url" {...props} className={className}>
      <path d="M3.58 6.6A10 10 0 0 1 20.42 6.6" />
      <path d="M8.3 6.6A4.4 10 0 0 1 15.7 6.6" />
      <path d="M1.6 9.4 2.95 14.6 4.3 10.4 5.65 14.6 7 9.4" />
      <path d="M9.3 9.4 10.65 14.6 12 10.4 13.35 14.6 14.7 9.4" />
      <path d="M17 9.4 18.35 14.6 19.7 10.4 21.05 14.6 22.4 9.4" />
      <path d="M20.42 17.4A10 10 0 0 1 3.58 17.4" />
      <path d="M15.7 17.4A4.4 10 0 0 1 8.3 17.4" />
    </svg>
  );
}

export function ApiTextIcon({ className }: IconProps) {
  return (
    <svg {...WIDE_SVG_PROPS} className={wideClassName(className)}>
      <path d="M1.4 18 4.9 6l3.5 12" />
      <path d="M2.7 14.3h4.4" />
      <path d="M11.1 18V6h2.7a3 3.1 0 0 1 0 6.2h-2.7" />
      <path d="M19.2 6h3.4" />
      <path d="M20.9 6v12" />
      <path d="M19.2 18h3.4" />
    </svg>
  );
}

export function SvgTextIcon({ className }: IconProps) {
  return (
    <svg {...WIDE_SVG_PROPS} className={wideClassName(className)}>
      <path d="M6.8 8.3c-.3-1.3-1.3-2.3-2.6-2.3-1.5 0-2.7 1.1-2.7 2.5 0 1.6 1.1 2.2 2.7 2.8 1.6.5 2.7 1.2 2.7 3.1 0 1.9-1.2 3.6-2.9 3.6-1.4 0-2.4-.9-2.7-2.2" />
      <path d="M9.2 6 12 18l2.8-12" />
      <path d="M22.3 8.2a3.8 6 0 1 0 .2 8.2v-4h-2.7" />
    </svg>
  );
}

export function Base64TextIcon({ className }: IconProps) {
  return (
    <svg {...WIDE_SVG_PROPS} className={wideClassName(className)}>
      <path d="M1.6 6v12" />
      <path d="M1.6 6h2.6a2.7 2.8 0 0 1 0 5.6H1.6" />
      <path d="M1.6 11.6h2.9a3 3.2 0 0 1 0 6.4H1.6" />
      <path d="M14.7 7.1a2.7 2.7 0 0 0-4.9 1.2v6.6a2.7 2.9 0 1 0 5.4 0 2.7 2.8 0 0 0-5.4 0" />
      <path d="M21.4 18V6l-4.2 8.2h5.6" />
    </svg>
  );
}
