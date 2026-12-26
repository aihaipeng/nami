import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import {
  compileThemesCss,
  DEFAULT_THEME_ID,
  sortThemes,
  validateThemeFile,
  type ThemeFile,
} from './src/themes/schema.ts';
import { namiThemesPlugin } from './src/themes/vitePlugin.ts';

export default defineConfig({
  plugins: [
    namiThemesPlugin({
      defaultThemeId: DEFAULT_THEME_ID,
      compileCss: compileThemesCss,
      buildPresets: (themes: readonly ThemeFile[]) => sortThemes(themes.map(validateThemeFile)),
    }),
    react(),
  ],
  clearScreen: false,
  envPrefix: ['VITE_', 'TAURI_ENV_'],
  build: {
    target: 'safari16',
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            { name: 'react-vendor', test: /node_modules[\\/](react|react-dom|scheduler)[\\/]/, priority: 20 },
            { name: 'vendor-shared', test: /node_modules[\\/](lucide-react|@tauri-apps[\\/]api)[\\/]/, minShareCount: 2, priority: 15 },
            { name: 'email-icons', test: /src[\\/]clipboard[\\/]emailIcons\.ts$/, priority: 10 },
            { name: 'shared-ui', test: /src[\\/]shared[\\/](FloatingPanel|ActionTooltip|SearchableDropdown|dialogFocus|useSegmentedGlide|useActionDone|OpenExternalIcon)\.tsx?$/, minShareCount: 2, priority: 8 },
            { name: 'settings-shared', test: /src[\\/]settings[\\/](SettingsField|SettingsToast)\.tsx$/, minShareCount: 2, priority: 8 },
          ],
          minSize: 10000,
        },
      },
    },
  },
  server: { watch: { ignored: ['**/src-tauri/**'] } },
  test: {
    projects: [
      { test: { name: 'ui', include: ['tests/frontend/unified-records-ui.test.tsx', 'tests/frontend/clipboard-settings-ui.test.tsx', 'tests/frontend/settings-ui.test.tsx', 'tests/frontend/clipboard-ui.test.tsx', 'tests/frontend/clipboard-bookmarks-ui.test.tsx', 'tests/frontend/clipboard-reorder-ui.test.tsx', 'tests/frontend/clipboard-detail-ui.test.tsx', 'tests/frontend/clipboard-translate-pane-ui.test.tsx', 'tests/frontend/translation-ui.test.tsx', 'src/shared/presentation.test.tsx', 'src/shared/useSegmentedGlide.test.tsx', 'src/clipboard/bookmarks.test.tsx', 'src/clipboard/clipboardClear.test.tsx'] } },
      { test: { name: 'functional', include: ['tests/frontend/translation-service-ui.test.tsx', 'src/clipboard/colorSwatch.test.ts', 'src/clipboard/contentRecognition.test.ts', 'src/clipboard/emailIcons.test.ts', 'src/clipboard/invisibleCharacters.test.ts', 'src/clipboard/previewText.test.ts', 'src/clipboard/smartDetail.test.ts', 'src/clipboard/imagePalette.test.ts', 'src/clipboard/translationSession.test.ts', 'src/clipboard/useClipboardReorder.test.ts', 'src/clipboard/useDetailRecordCaches.test.tsx', 'src/settings/appFuzzySearch.test.ts', 'src/settings/wallpaperCrop.test.ts', 'src/shared/source.test.ts', 'src/shared/shortcuts.test.ts', 'src/shared/translationCache.test.ts', 'src/shared/translationPipeline.test.ts', 'src/shared/virtualList.test.ts', 'src/shared/windowOpacity.test.ts', 'src/themes/themes.test.ts'] } },
      { test: { name: 'dfx-reliability', include: ['tests/frontend/native-bridge-ui.test.tsx', 'tests/frontend/translation-reliability.test.tsx'] } },
      { test: { name: 'dfx-security', include: ['tests/frontend/translation-security.test.tsx', 'src/shared/input.test.ts'] } },
      { test: { name: 'dfx-compatibility', include: ['tests/frontend/platform-history-ui.test.tsx', 'src/shared/locale.test.ts'] } },
      {
        test: {
          name: 'tooling',
          environment: 'node',
          include: [
            'tests/tools/repo-invariants.test.ts',
            'tests/tools/record-divider.test.ts',
            'tests/tools/startup.test.ts',
            'tests/tools/test-catalog.test.ts',
            'tests/tools/dev.test.ts',
            'tests/tools/git-hooks.test.ts',
            'tests/tools/local-app.test.ts',
            'tests/tools/benchmark-disk.test.ts',
            'tests/tools/resource-benchmark.test.ts',
            'tests/tools/native-ui-unit.test.ts',
            'tests/tools/portable-ui-unit.test.ts',
            'tests/native/deep-scroll-probe.test.ts',
          ],
        },
      },
    ],
  },
});
