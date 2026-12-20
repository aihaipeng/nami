import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Plugin } from 'vite';
import type { ThemeFile, ThemePreset } from './schema.ts';

const VIRTUAL_THEMES_CSS_ID = 'virtual:nami-themes.css';
const RESOLVED_THEMES_CSS_ID = '\0virtual:nami-themes.css';
const VIRTUAL_THEMES_META_ID = 'virtual:nami-themes';
const RESOLVED_THEMES_META_ID = '\0virtual:nami-themes';
const THEMES_DIR = fileURLToPath(new URL('.', import.meta.url));

function readThemeFiles(): { files: string[]; themes: ThemeFile[] } {
  const files = fs.readdirSync(THEMES_DIR)
    .filter((entry) => entry.endsWith('.json'))
    .sort()
    .map((entry) => path.join(THEMES_DIR, entry));
  const themes = files.map((file) => JSON.parse(fs.readFileSync(file, 'utf8')) as ThemeFile);
  return { files, themes };
}

export interface NamiThemesPluginOptions {
  readonly defaultThemeId: string;
  readonly compileCss: (themes: readonly ThemeFile[]) => string;
  readonly buildPresets: (themes: readonly ThemeFile[]) => readonly ThemePreset[];
}

export function namiThemesPlugin({ defaultThemeId, compileCss, buildPresets }: NamiThemesPluginOptions): Plugin {
  return {
    name: 'nami-themes',
    enforce: 'pre',
    resolveId(id) {
      if (id === VIRTUAL_THEMES_CSS_ID) return RESOLVED_THEMES_CSS_ID;
      if (id === VIRTUAL_THEMES_META_ID) return RESOLVED_THEMES_META_ID;
      return null;
    },
    load(id) {
      if (id !== RESOLVED_THEMES_CSS_ID && id !== RESOLVED_THEMES_META_ID) return null;
      const { files, themes } = readThemeFiles();
      for (const file of files) this.addWatchFile(file);
      if (id === RESOLVED_THEMES_CSS_ID) {
        return compileCss(themes);
      }
      const presets = buildPresets(themes);
      return `export const DEFAULT_THEME_ID = ${JSON.stringify(defaultThemeId)};\nexport const THEME_PRESETS = ${JSON.stringify(presets)};\n`;
    },
    configureServer(server) {
      const reload = (file: string) => {
        if (path.dirname(file) !== THEMES_DIR || !file.endsWith('.json')) return;
        let invalidated = false;
        for (const moduleId of [RESOLVED_THEMES_CSS_ID, RESOLVED_THEMES_META_ID]) {
          const mod = server.moduleGraph.getModuleById(moduleId);
          if (mod) {
            server.moduleGraph.invalidateModule(mod);
            invalidated = true;
          }
        }
        if (invalidated) {
          server.ws.send({ type: 'full-reload' });
        }
      };
      server.watcher.on('add', reload);
      server.watcher.on('change', reload);
      server.watcher.on('unlink', reload);
    },
  };
}
