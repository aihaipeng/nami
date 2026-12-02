import type { Plugin } from 'vite';
import type { ThemeFile, ThemePreset } from './schema';

export interface ThemePluginCompiler {
  readonly defaultThemeId: string;
  readonly compileCss: (themes: readonly ThemeFile[]) => string;
  readonly buildPresets: (themes: readonly ThemeFile[]) => readonly ThemePreset[];
}

export declare function namiThemesPlugin(compiler: ThemePluginCompiler): Plugin;
