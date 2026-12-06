import { describe, expect, it } from 'vitest';
import { clipboardSamples } from './input';
import { resolveLanguage, translator } from './i18n';

describe('P0 synthetic samples and locale', () => {
  it('preserves multiline and Unicode content', () => {
    expect(clipboardSamples[1].text).toBe('第一行 / First line\n\n第三行 / Third line\n');
    expect(clipboardSamples[2].text).toContain('🌊 — 100%_literal');
  });

  it('resolves explicit zh-CN and defaults all other locales to English', () => {
    expect(resolveLanguage('zh-CN')).toBe('zh-CN');
    expect(resolveLanguage('en')).toBe('en');
    expect(resolveLanguage('system' as never)).toBe('en');
  });

  it('returns cached translator references for the same resolved language', () => {
    expect(translator('en')).toBe(translator('en'));
    expect(translator('zh-CN')).toBe(translator('zh-CN'));
    expect(translator('en')).not.toBe(translator('zh-CN'));
  });
});
