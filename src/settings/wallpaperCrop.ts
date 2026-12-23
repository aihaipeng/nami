import {
  WALLPAPER_CANVAS_HEIGHT,
  WALLPAPER_CANVAS_WIDTH,
  type WallpaperCropRect,
} from '../shared/contracts';

export const WALLPAPER_CROP_ASPECT = WALLPAPER_CANVAS_WIDTH / WALLPAPER_CANVAS_HEIGHT;
export const MIN_CROP_SCALE = 0.2;
export const MIN_CROP_DISPLAY_PX = 36;

export type CropHandle = 'nw' | 'ne' | 'sw' | 'se';

export interface FittedImageRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

export function computeMaxCropNormalized(imgW: number, imgH: number): { maxW: number; maxH: number } {
  if (!Number.isFinite(imgW) || !Number.isFinite(imgH) || imgW <= 0 || imgH <= 0) {
    return { maxW: 1, maxH: 1 };
  }
  const imgAspect = imgW / imgH;
  if (imgAspect >= WALLPAPER_CROP_ASPECT) {
    return {
      maxW: Math.min(1, Math.max(0, WALLPAPER_CROP_ASPECT / imgAspect)),
      maxH: 1,
    };
  }
  return {
    maxW: 1,
    maxH: Math.min(1, Math.max(0, imgAspect / WALLPAPER_CROP_ASPECT)),
  };
}

export function computeDefaultWallpaperCrop(imgW: number, imgH: number): WallpaperCropRect {
  const { maxW, maxH } = computeMaxCropNormalized(imgW, imgH);
  return {
    x: (1 - maxW) * 0.5,
    y: (1 - maxH) * 0.5,
    width: maxW,
    height: maxH,
  };
}

export function isDefaultWallpaperCrop(
  crop: WallpaperCropRect,
  imgW: number,
  imgH: number,
  epsilon = 1e-3,
): boolean {
  const def = computeDefaultWallpaperCrop(imgW, imgH);
  return (
    Math.abs(crop.x - def.x) <= epsilon
    && Math.abs(crop.y - def.y) <= epsilon
    && Math.abs(crop.width - def.width) <= epsilon
    && Math.abs(crop.height - def.height) <= epsilon
  );
}

export function computeFittedImageRect(
  stageW: number,
  stageH: number,
  imgW: number,
  imgH: number,
): FittedImageRect {
  if (stageW <= 0 || stageH <= 0 || imgW <= 0 || imgH <= 0) {
    return { left: 0, top: 0, width: Math.max(0, stageW), height: Math.max(0, stageH) };
  }
  const scale = Math.min(stageW / imgW, stageH / imgH);
  const width = imgW * scale;
  const height = imgH * scale;
  return {
    left: (stageW - width) * 0.5,
    top: (stageH - height) * 0.5,
    width,
    height,
  };
}

export function moveWallpaperCrop(
  crop: WallpaperCropRect,
  dxNorm: number,
  dyNorm: number,
): WallpaperCropRect {
  const width = Math.min(1, Math.max(0.01, crop.width));
  const height = Math.min(1, Math.max(0.01, crop.height));
  const x = Math.min(Math.max(0, crop.x + dxNorm), Math.max(0, 1 - width));
  const y = Math.min(Math.max(0, crop.y + dyNorm), Math.max(0, 1 - height));
  return { x, y, width, height };
}

export function resizeWallpaperCrop(
  startCrop: WallpaperCropRect,
  handle: CropHandle,
  dxPx: number,
  dyPx: number,
  dispW: number,
  dispH: number,
  imgW: number,
  imgH: number,
): WallpaperCropRect {
  if (dispW <= 0 || dispH <= 0 || imgW <= 0 || imgH <= 0) {
    return startCrop;
  }
  const sx = startCrop.x * dispW;
  const sy = startCrop.y * dispH;
  const sw = startCrop.width * dispW;
  const sh = startCrop.height * dispH;

  const isLeft = handle === 'nw' || handle === 'sw';
  const isTop = handle === 'nw' || handle === 'ne';

  const anchorX = isLeft ? sx + sw : sx;
  const anchorY = isTop ? sy + sh : sy;
  const movingX = (isLeft ? sx : sx + sw) + dxPx;
  const movingY = (isTop ? sy : sy + sh) + dyPx;

  const rawW = isLeft ? anchorX - movingX : movingX - anchorX;
  const rawH = isTop ? anchorY - movingY : movingY - anchorY;

  const A = WALLPAPER_CROP_ASPECT;
  const { maxH: maxNormH } = computeMaxCropNormalized(imgW, imgH);
  const fullMaxHPx = maxNormH * dispH;

  const availW = isLeft ? anchorX : dispW - anchorX;
  const availH = isTop ? anchorY : dispH - anchorY;
  const maxH = Math.max(0, Math.min(availH, availW / A));
  const minH = Math.min(
    maxH,
    Math.max(fullMaxHPx * MIN_CROP_SCALE, MIN_CROP_DISPLAY_PX),
  );

  // Project pointer displacement onto the aspect-locked diagonal (A, 1).
  const projectedH = (rawW * A + rawH) / (A * A + 1);
  const nextH = Math.min(maxH, Math.max(minH, projectedH));
  const nextW = nextH * A;

  const left = isLeft ? anchorX - nextW : anchorX;
  const top = isTop ? anchorY - nextH : anchorY;

  const width = Math.min(1, nextW / dispW);
  const height = Math.min(1, nextH / dispH);
  const x = Math.min(Math.max(0, left / dispW), Math.max(0, 1 - width));
  const y = Math.min(Math.max(0, top / dispH), Math.max(0, 1 - height));

  return { x, y, width, height };
}
