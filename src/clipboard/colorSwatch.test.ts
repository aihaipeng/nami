import { describe, expect, it } from 'vitest';
import { swatchCheckColor, swatchTone } from './colorSwatch';

describe('colorSwatch', () => {
  it('classifies only near-dark and near-light opaque colors and leaves mid-contrast swatches borderless', () => {
    expect(swatchTone('#0c0309')).toBe('dark');
    expect(swatchTone('#2b1832')).toBe('dark');
    expect(swatchTone('#3b275a')).toBe('dark');
    expect(swatchTone('#1e293b')).toBe('dark');
    expect(swatchTone('#ffffff')).toBe('light');
    expect(swatchTone('#f5f5f7')).toBe('light');
    expect(swatchTone('#e5e7eb')).toBe('light');

    expect(swatchTone('#808080')).toBeUndefined();
    expect(swatchTone('#c23786')).toBeUndefined();
    expect(swatchTone('#793a79')).toBeUndefined();
    expect(swatchTone('#38bdf8')).toBeUndefined();
    expect(swatchTone('#facc15')).toBeUndefined();

    // Alpha colors rely on the checkerboard rim instead of opaque tone rims.
    expect(swatchTone('#00000080', true)).toBeUndefined();
    expect(swatchTone('rgb(0 0 0 / 50%)', true)).toBeUndefined();
  });

  it('supports normalized rgb, hsl, and oklch cssColor formats', () => {
    expect(swatchTone('rgb(12 3 9)')).toBe('dark');
    expect(swatchTone('rgb(100% 100% 100%)')).toBe('light');
    expect(swatchTone('rgb(194 55 134)')).toBeUndefined();
    expect(swatchTone('hsl(240deg 30% 10%)')).toBe('dark');
    expect(swatchTone('hsl(0deg 0% 96%)')).toBe('light');
    expect(swatchTone('hsl(326deg 56% 49%)')).toBeUndefined();
    expect(swatchTone('oklch(0.2 0.05 280deg)')).toBe('dark');
    expect(swatchTone('oklch(96% 0.01 90deg)')).toBe('light');
    expect(swatchTone('oklch(0.65 0.18 250deg)')).toBeUndefined();
  });

  it('picks high-contrast check ink colors across the luminance spectrum', () => {
    expect(swatchCheckColor('#1E293B')).toBe('#FFFFFF');
    expect(swatchCheckColor('#737373')).toBe('#FFFFFF');
    expect(swatchCheckColor('#38BDF8')).toBe('#141518');
    expect(swatchCheckColor('#FACC15')).toBe('#141518');
    expect(swatchCheckColor('#FFFFFF')).toBe('#141518');
  });
});
