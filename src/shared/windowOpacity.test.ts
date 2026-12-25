import { describe, expect, it } from 'vitest';
import { resolveWindowTintAlpha } from './contracts';

describe('resolveWindowTintAlpha', () => {
  it('allows full 0..1 range when a native backdrop is active without wallpaper', () => {
    expect(resolveWindowTintAlpha(0, false, true)).toBe(0);
    expect(resolveWindowTintAlpha(15, false, true)).toBe(0.15);
    expect(resolveWindowTintAlpha(72, false, true)).toBe(0.72);
    expect(resolveWindowTintAlpha(100, false, true)).toBe(1);
  });

  it('allows full 0..1 range when a custom wallpaper is active', () => {
    expect(resolveWindowTintAlpha(0, true, false)).toBe(0);
    expect(resolveWindowTintAlpha(20, true, false)).toBe(0.2);
    expect(resolveWindowTintAlpha(100, true, false)).toBe(1);
  });

  it('keeps the 0.3 readability floor for non-native preview without wallpaper', () => {
    expect(resolveWindowTintAlpha(0, false, false)).toBe(0.3);
    expect(resolveWindowTintAlpha(29, false, false)).toBe(0.3);
    expect(resolveWindowTintAlpha(30, false, false)).toBe(0.3);
    expect(resolveWindowTintAlpha(72, false, false)).toBe(0.72);
  });
});
