import { describe, expect, it } from 'vitest';
import {
  computeDefaultWallpaperCrop,
  computeFittedImageRect,
  isDefaultWallpaperCrop,
  MIN_CROP_SCALE,
  moveWallpaperCrop,
  resizeWallpaperCrop,
  WALLPAPER_CROP_ASPECT,
  type CropHandle,
} from './wallpaperCrop';

function cropPixelAspect(crop: { width: number; height: number }, imgW: number, imgH: number): number {
  return (crop.width * imgW) / (crop.height * imgH);
}

describe('wallpaperCrop', () => {
  it('computes maximal centered default crops with exact 1120:760 aspect ratio', () => {
    const cases: Array<[number, number]> = [
      [1920, 1080],
      [1080, 1920],
      [1000, 1000],
      [1120, 760],
    ];
    for (const [w, h] of cases) {
      const crop = computeDefaultWallpaperCrop(w, h);
      expect(crop.x).toBeGreaterThanOrEqual(0);
      expect(crop.y).toBeGreaterThanOrEqual(0);
      expect(crop.x + crop.width).toBeLessThanOrEqual(1 + 1e-9);
      expect(crop.y + crop.height).toBeLessThanOrEqual(1 + 1e-9);
      expect(cropPixelAspect(crop, w, h)).toBeCloseTo(WALLPAPER_CROP_ASPECT, 6);
      expect(crop.x + crop.width * 0.5).toBeCloseTo(0.5, 6);
      expect(crop.y + crop.height * 0.5).toBeCloseTo(0.5, 6);
      expect(isDefaultWallpaperCrop(crop, w, h)).toBe(true);
    }

    const landscape = computeDefaultWallpaperCrop(1920, 1080);
    expect(landscape.height).toBeCloseTo(1, 9);
    expect(landscape.width).toBeLessThan(1);

    const portrait = computeDefaultWallpaperCrop(1080, 1920);
    expect(portrait.width).toBeCloseTo(1, 9);
    expect(portrait.height).toBeLessThan(1);

    const exact = computeDefaultWallpaperCrop(1120, 760);
    expect(exact).toEqual({ x: 0, y: 0, width: 1, height: 1 });
  });

  it('clamps movement strictly inside [0, 1]', () => {
    const crop = computeDefaultWallpaperCrop(1920, 1080);
    const leftEdge = moveWallpaperCrop(crop, -1, -1);
    expect(leftEdge.x).toBe(0);
    expect(leftEdge.y).toBe(0);
    expect(leftEdge.width).toBe(crop.width);
    expect(leftEdge.height).toBe(crop.height);

    const rightEdge = moveWallpaperCrop(crop, 2, 2);
    expect(rightEdge.x).toBeCloseTo(1 - crop.width, 9);
    expect(rightEdge.y).toBeCloseTo(1 - crop.height, 9);
    expect(isDefaultWallpaperCrop(rightEdge, 1920, 1080)).toBe(false);
  });

  it('resizes from all four corners while anchoring the opposite corner and locking aspect', () => {
    const imgW = 1920;
    const imgH = 1080;
    const dispW = 480;
    const dispH = 270;
    const start = {
      x: 0.2,
      y: 0.15,
      width: 0.4,
      height: (0.4 * imgW) / (WALLPAPER_CROP_ASPECT * imgH),
    };

    const cases: Array<{ handle: CropHandle; dx: number; dy: number; anchorX: number; anchorY: number }> = [
      { handle: 'nw', dx: 24, dy: 16, anchorX: start.x + start.width, anchorY: start.y + start.height },
      { handle: 'ne', dx: -20, dy: 14, anchorX: start.x, anchorY: start.y + start.height },
      { handle: 'sw', dx: 18, dy: -12, anchorX: start.x + start.width, anchorY: start.y },
      { handle: 'se', dx: -28, dy: -18, anchorX: start.x, anchorY: start.y },
    ];

    for (const c of cases) {
      const next = resizeWallpaperCrop(start, c.handle, c.dx, c.dy, dispW, dispH, imgW, imgH);
      expect(cropPixelAspect(next, imgW, imgH)).toBeCloseTo(WALLPAPER_CROP_ASPECT, 5);
      expect(next.x).toBeGreaterThanOrEqual(0);
      expect(next.y).toBeGreaterThanOrEqual(0);
      expect(next.x + next.width).toBeLessThanOrEqual(1 + 1e-9);
      expect(next.y + next.height).toBeLessThanOrEqual(1 + 1e-9);

      const nextAnchorX = c.handle === 'nw' || c.handle === 'sw' ? next.x + next.width : next.x;
      const nextAnchorY = c.handle === 'nw' || c.handle === 'ne' ? next.y + next.height : next.y;
      expect(nextAnchorX).toBeCloseTo(c.anchorX, 5);
      expect(nextAnchorY).toBeCloseTo(c.anchorY, 5);
    }

    // Extreme shrink respects MIN_CROP_SCALE.
    const shrunk = resizeWallpaperCrop(start, 'se', -1000, -1000, dispW, dispH, imgW, imgH);
    const def = computeDefaultWallpaperCrop(imgW, imgH);
    expect(shrunk.height).toBeGreaterThanOrEqual(def.height * MIN_CROP_SCALE - 1e-6);
    expect(cropPixelAspect(shrunk, imgW, imgH)).toBeCloseTo(WALLPAPER_CROP_ASPECT, 5);

    // Extreme grow clamps inside image bounds.
    const grown = resizeWallpaperCrop(start, 'se', 1000, 1000, dispW, dispH, imgW, imgH);
    expect(grown.x + grown.width).toBeLessThanOrEqual(1 + 1e-9);
    expect(grown.y + grown.height).toBeLessThanOrEqual(1 + 1e-9);
    expect(cropPixelAspect(grown, imgW, imgH)).toBeCloseTo(WALLPAPER_CROP_ASPECT, 5);
  });

  it('fits landscape and portrait images inside the crop stage using contain math', () => {
    const landscape = computeFittedImageRect(448, 272, 1920, 1080);
    expect(landscape.width).toBeCloseTo(448, 4);
    expect(landscape.height).toBeCloseTo(252, 4);
    expect(landscape.left).toBeCloseTo(0, 4);
    expect(landscape.top).toBeCloseTo(10, 4);

    const portrait = computeFittedImageRect(448, 272, 1080, 1920);
    expect(portrait.height).toBeCloseTo(272, 4);
    expect(portrait.width).toBeCloseTo(153, 4);
    expect(portrait.top).toBeCloseTo(0, 4);
    expect(portrait.left).toBeCloseTo((448 - 153) * 0.5, 4);
  });
});
