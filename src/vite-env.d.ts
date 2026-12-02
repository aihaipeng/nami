/// <reference types="vite/client" />

declare module 'virtual:nami-themes.css';
declare module 'virtual:nami-themes' {
  import type { ThemePreset } from './themes/schema';
  export const DEFAULT_THEME_ID: string;
  export const THEME_PRESETS: readonly ThemePreset[];
}
