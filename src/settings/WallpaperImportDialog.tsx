import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type DragEvent,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { Image as ImageIcon } from 'lucide-react';
import {
  DEFAULT_WALLPAPER_OPACITY,
  WALLPAPER_CANVAS_HEIGHT,
  WALLPAPER_CANVAS_WIDTH,
  type StagedWallpaperPreview,
  type WallpaperCropRect,
  type WallpaperItem,
} from '../shared/contracts';
import type { Translate } from '../shared/i18n';
import { SettingsDialog } from './SettingsDialog';
import {
  computeDefaultWallpaperCrop,
  computeFittedImageRect,
  moveWallpaperCrop,
  resizeWallpaperCrop,
  type CropHandle,
} from './wallpaperCrop';

const MAX_SOURCE_BYTES = 20 * 1024 * 1024;
const ALLOWED_MIME_TYPES = new Set(['image/png', 'image/jpeg', 'image/webp', 'image/heic', 'image/heif', 'image/avif']);
const ALLOWED_EXT_RE = /\.(png|jpe?g|webp|heic|heif|avif)$/i;
const DEFAULT_STAGE_SIZE = { width: 448, height: 272 };
const CROP_HANDLES: readonly CropHandle[] = ['nw', 'ne', 'sw', 'se'];

function isAllowedBrowserFile(file: File): boolean {
  if (file.type && ALLOWED_MIME_TYPES.has(file.type.toLowerCase())) return true;
  return ALLOWED_EXT_RE.test(file.name);
}

interface CropDragState {
  kind: 'move' | CropHandle;
  pointerId: number;
  startX: number;
  startY: number;
  startCrop: WallpaperCropRect;
  dispW: number;
  dispH: number;
}

async function renderBrowserCroppedPair(
  srcUrl: string,
  crop: WallpaperCropRect,
): Promise<{ fullUrl: string; thumbUrl: string } | null> {
  if (typeof document === 'undefined' || typeof Image === 'undefined') return null;
  try {
    const img = await new Promise<HTMLImageElement>((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error('decode_failed'));
      el.src = srcUrl;
    });
    const natW = img.naturalWidth;
    const natH = img.naturalHeight;
    if (natW <= 0 || natH <= 0) return null;

    const fullCanvas = document.createElement('canvas');
    fullCanvas.width = WALLPAPER_CANVAS_WIDTH;
    fullCanvas.height = WALLPAPER_CANVAS_HEIGHT;
    const fullCtx = fullCanvas.getContext('2d');
    if (!fullCtx) return null;
    fullCtx.fillStyle = '#181a1f';
    fullCtx.fillRect(0, 0, fullCanvas.width, fullCanvas.height);
    fullCtx.drawImage(
      img,
      crop.x * natW,
      crop.y * natH,
      crop.width * natW,
      crop.height * natH,
      0,
      0,
      fullCanvas.width,
      fullCanvas.height,
    );

    const thumbCanvas = document.createElement('canvas');
    thumbCanvas.width = 240;
    thumbCanvas.height = 150;
    const thumbCtx = thumbCanvas.getContext('2d');
    if (!thumbCtx) return null;
    const scale = Math.max(thumbCanvas.width / fullCanvas.width, thumbCanvas.height / fullCanvas.height);
    const drawW = fullCanvas.width * scale;
    const drawH = fullCanvas.height * scale;
    thumbCtx.fillStyle = '#181a1f';
    thumbCtx.fillRect(0, 0, thumbCanvas.width, thumbCanvas.height);
    thumbCtx.drawImage(
      fullCanvas,
      (thumbCanvas.width - drawW) * 0.5,
      (thumbCanvas.height - drawH) * 0.5,
      drawW,
      drawH,
    );

    return {
      fullUrl: fullCanvas.toDataURL('image/jpeg', 0.84),
      thumbUrl: thumbCanvas.toDataURL('image/jpeg', 0.78),
    };
  } catch {
    return null;
  }
}

export function WallpaperImportDialog({
  t,
  native,
  onClose,
  onCommitted,
  command,
}: {
  t: Translate;
  native: boolean;
  onClose: () => void;
  onCommitted: (item: WallpaperItem) => void;
  command: (name: string, args?: Record<string, unknown>) => Promise<void>;
}) {
  const fileInputRef = useRef<HTMLInputElement>(null);
  const cancelBtnRef = useRef<HTMLButtonElement>(null);
  const dropzoneRef = useRef<HTMLButtonElement>(null);
  const stageInnerRef = useRef<HTMLDivElement>(null);
  const dragStateRef = useRef<CropDragState | null>(null);
  const blobUrlRef = useRef<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const [activeDrag, setActiveDrag] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [staged, setStaged] = useState<StagedWallpaperPreview | null>(null);
  const [imageSize, setImageSize] = useState<{ width: number; height: number } | null>(null);
  const [crop, setCrop] = useState<WallpaperCropRect | null>(null);
  const [stageSize, setStageSize] = useState(DEFAULT_STAGE_SIZE);

  const revokePreviewBlob = useCallback(() => {
    if (blobUrlRef.current) {
      URL.revokeObjectURL(blobUrlRef.current);
      blobUrlRef.current = null;
    }
  }, []);

  useEffect(() => revokePreviewBlob, [revokePreviewBlob]);

  const applyStagedPreview = useCallback((preview: StagedWallpaperPreview) => {
    setStaged(preview);
    const width = preview.width > 0 ? preview.width : WALLPAPER_CANVAS_WIDTH;
    const height = preview.height > 0 ? preview.height : WALLPAPER_CANVAS_HEIGHT;
    setImageSize({ width, height });
    setCrop(computeDefaultWallpaperCrop(width, height));
    setActiveDrag(false);
    dragStateRef.current = null;
  }, []);

  useLayoutEffect(() => {
    const node = stageInnerRef.current;
    if (!staged || !node) return;
    const measure = () => {
      const rect = node.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        setStageSize((prev) => (
          Math.abs(prev.width - rect.width) < 0.5 && Math.abs(prev.height - rect.height) < 0.5
            ? prev
            : { width: rect.width, height: rect.height }
        ));
      }
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    return () => observer.disconnect();
  }, [staged]);

  const handleClose = useCallback(() => {
    revokePreviewBlob();
    if (native) {
      void invoke('wallpaper_stage_clear').catch(() => {});
    }
    onClose();
  }, [native, onClose, revokePreviewBlob]);

  const stageNativePath = useCallback(async (filePath: string) => {
    setError(null);
    setBusy(true);
    try {
      const preview = await invoke<StagedWallpaperPreview>('wallpaper_stage_path', { path: filePath });
      applyStagedPreview(preview);
    } catch {
      setError(t('wallpaperErrorFailed'));
    } finally {
      setBusy(false);
    }
  }, [applyStagedPreview, t]);

  useEffect(() => {
    if (!native) return;
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const register = (promise: Promise<() => void>) => {
      void promise
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlisteners.push(fn);
          }
        })
        .catch(() => {});
    };

    void invoke('wallpaper_drop_active_set', { active: true }).catch(() => {});
    register(listen<boolean>('wallpaper_drop_hover', (event) => {
      if (!disposed) setDragging(Boolean(event.payload));
    }));
    register(listen<boolean>('wallpaper_drop_busy', (event) => {
      if (!disposed && event.payload) {
        setError(null);
        setBusy(true);
      }
    }));
    register(listen<StagedWallpaperPreview>('wallpaper_drop_staged', (event) => {
      if (disposed) return;
      setDragging(false);
      setBusy(false);
      setError(null);
      applyStagedPreview(event.payload);
    }));
    register(listen<string>('wallpaper_drop_error', () => {
      if (disposed) return;
      setDragging(false);
      setBusy(false);
      setError(t('wallpaperErrorFailed'));
    }));

    const webview = getCurrentWebview();
    if (typeof webview.onDragDropEvent === 'function') {
      register(webview.onDragDropEvent((event) => {
        if (disposed) return;
        const payload = event.payload;
        if (payload.type === 'enter' || payload.type === 'over') {
          setDragging(true);
          return;
        }
        if (payload.type === 'leave') {
          setDragging(false);
          return;
        }
        setDragging(false);
        if (payload.paths.length !== 1) {
          setError(t('wallpaperErrorFailed'));
          return;
        }
        void stageNativePath(payload.paths[0]);
      }));
    }

    return () => {
      disposed = true;
      for (const fn of unlisteners) fn();
      void invoke('wallpaper_drop_active_set', { active: false }).catch(() => {});
    };
  }, [applyStagedPreview, native, stageNativePath, t]);

  const stageBrowserFile = useCallback((file: File) => {
    setError(null);
    if (!isAllowedBrowserFile(file) || file.size > MAX_SOURCE_BYTES) {
      setError(t('wallpaperErrorFailed'));
      return;
    }
    revokePreviewBlob();
    const previewUrl = typeof URL.createObjectURL === 'function'
      ? URL.createObjectURL(file)
      : 'data:image/jpeg;base64,';
    if (previewUrl.startsWith('blob:')) {
      blobUrlRef.current = previewUrl;
    }
    applyStagedPreview({
      token: `preview-${Date.now()}`,
      name: file.name.replace(/\.[^.]+$/, '') || 'Wallpaper',
      width: 1920,
      height: 1080,
      previewDataUrl: previewUrl,
    });
  }, [applyStagedPreview, revokePreviewBlob, t]);

  const openPicker = useCallback(async () => {
    if (busy) return;
    setError(null);
    if (!native) {
      if (fileInputRef.current) {
        fileInputRef.current.value = '';
        fileInputRef.current.click();
      }
      return;
    }
    setBusy(true);
    try {
      const preview = await invoke<StagedWallpaperPreview | null>('wallpaper_pick');
      if (preview) {
        applyStagedPreview(preview);
      }
    } catch {
      setError(t('wallpaperErrorFailed'));
    } finally {
      setBusy(false);
    }
  }, [applyStagedPreview, busy, native, t]);

  const effectiveImageSize = imageSize ?? {
    width: staged?.width && staged.width > 0 ? staged.width : WALLPAPER_CANVAS_WIDTH,
    height: staged?.height && staged.height > 0 ? staged.height : WALLPAPER_CANVAS_HEIGHT,
  };
  const activeCrop = crop ?? computeDefaultWallpaperCrop(effectiveImageSize.width, effectiveImageSize.height);
  const fitted = useMemo(
    () => computeFittedImageRect(
      stageSize.width,
      stageSize.height,
      effectiveImageSize.width,
      effectiveImageSize.height,
    ),
    [effectiveImageSize.height, effectiveImageSize.width, stageSize.height, stageSize.width],
  );

  const handleConfirm = useCallback(async () => {
    if (!staged || busy) return;
    setError(null);
    setBusy(true);
    try {
      if (native) {
        const created = await invoke<WallpaperItem>('wallpaper_commit', {
          token: staged.token,
          crop: activeCrop,
        });
        onCommitted(created);
        onClose();
        return;
      }
      const rendered = await renderBrowserCroppedPair(staged.previewDataUrl, activeCrop);
      const created: WallpaperItem = {
        id: `preview-wp-${Date.now()}`,
        name: staged.name,
        width: WALLPAPER_CANVAS_WIDTH,
        height: WALLPAPER_CANVAS_HEIGHT,
        opacity: DEFAULT_WALLPAPER_OPACITY,
        createdAt: Date.now(),
        thumbUrl: rendered?.thumbUrl ?? staged.previewDataUrl,
        imageUrl: rendered?.fullUrl ?? staged.previewDataUrl,
      };
      await command('wallpaper_commit', { item: created });
      onCommitted(created);
      onClose();
    } catch {
      setError(t('wallpaperErrorFailed'));
    } finally {
      setBusy(false);
    }
  }, [activeCrop, busy, command, native, onClose, onCommitted, staged, t]);

  const onBrowserDrop = (event: DragEvent<HTMLElement>) => {
    event.preventDefault();
    event.stopPropagation();
    setDragging(false);
    if (native || busy) return;
    const files = Array.from(event.dataTransfer?.files ?? []);
    if (files.length !== 1) {
      setError(t('wallpaperErrorFailed'));
      return;
    }
    stageBrowserFile(files[0]);
  };

  const browserDragProps = {
    onDragEnter: (event: DragEvent<HTMLElement>) => {
      event.preventDefault();
      if (!native) setDragging(true);
    },
    onDragOver: (event: DragEvent<HTMLElement>) => {
      event.preventDefault();
      if (!native) setDragging(true);
    },
    onDragLeave: (event: DragEvent<HTMLElement>) => {
      event.preventDefault();
      if (!native) setDragging(false);
    },
    onDrop: onBrowserDrop,
  };

  const onFileInputChange = (event: ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(event.target.files ?? []);
    if (files.length !== 1) {
      setError(t('wallpaperErrorFailed'));
      return;
    }
    stageBrowserFile(files[0]);
  };

  const beginCropDrag = (
    event: ReactPointerEvent<HTMLElement>,
    kind: 'move' | CropHandle,
  ) => {
    if (event.button !== 0 || busy || !staged) return;
    event.preventDefault();
    event.stopPropagation();
    const dispW = fitted.width > 0 ? fitted.width : DEFAULT_STAGE_SIZE.width;
    const dispH = fitted.height > 0 ? fitted.height : DEFAULT_STAGE_SIZE.height;
    dragStateRef.current = {
      kind,
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      startCrop: activeCrop,
      dispW,
      dispH,
    };
    setActiveDrag(true);
    try {
      event.currentTarget.setPointerCapture?.(event.pointerId);
    } catch {
      // Ignore synthetic pointer events without an active capture target.
    }
  };

  const updateCropDrag = (event: ReactPointerEvent<HTMLElement>) => {
    const drag = dragStateRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    const dxPx = event.clientX - drag.startX;
    const dyPx = event.clientY - drag.startY;
    if (drag.kind === 'move') {
      setCrop(moveWallpaperCrop(drag.startCrop, dxPx / drag.dispW, dyPx / drag.dispH));
    } else {
      setCrop(
        resizeWallpaperCrop(
          drag.startCrop,
          drag.kind,
          dxPx,
          dyPx,
          drag.dispW,
          drag.dispH,
          effectiveImageSize.width,
          effectiveImageSize.height,
        ),
      );
    }
  };

  const endCropDrag = (event: ReactPointerEvent<HTMLElement>) => {
    const drag = dragStateRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    event.stopPropagation();
    dragStateRef.current = null;
    setActiveDrag(false);
    try {
      event.currentTarget.releasePointerCapture?.(event.pointerId);
    } catch {
      // Ignore if pointer capture was already released.
    }
  };

  const onCropKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (busy) return;
    const step = event.shiftKey ? 0.05 : 0.02;
    let dx = 0;
    let dy = 0;
    if (event.key === 'ArrowLeft') dx = -step;
    else if (event.key === 'ArrowRight') dx = step;
    else if (event.key === 'ArrowUp') dy = -step;
    else if (event.key === 'ArrowDown') dy = step;
    else return;
    event.preventDefault();
    event.stopPropagation();
    setCrop((current) => moveWallpaperCrop(current ?? activeCrop, dx, dy));
  };

  const onDialogKeyDown = (event: KeyboardEvent<HTMLDialogElement>) => {
    if (event.key !== 'Enter' || event.nativeEvent.isComposing || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) {
      return;
    }
    if (!staged || busy) return;
    const active = document.activeElement;
    if (active === cancelBtnRef.current || active === dropzoneRef.current) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    void handleConfirm();
  };

  const cropStyle = {
    left: `${activeCrop.x * 100}%`,
    top: `${activeCrop.y * 100}%`,
    width: `${activeCrop.width * 100}%`,
    height: `${activeCrop.height * 100}%`,
  };

  return (
    <SettingsDialog
      className="wallpaper-import-dialog"
      title={t('wallpaperImportTitle')}
      icon={<ImageIcon aria-hidden="true" />}
      loading={busy}
      onClose={handleClose}
      onKeyDown={onDialogKeyDown}
    >
      <div className="wallpaper-modal-body">
        {staged ? (
          <div
            className="wallpaper-crop-stage"
            data-dragging={dragging ? 'true' : undefined}
            data-error={error ? 'true' : undefined}
            {...browserDragProps}
          >
            <div ref={stageInnerRef} className="wallpaper-crop-stage-inner">
              <div
                className="wallpaper-crop-canvas"
                style={{
                  left: `${fitted.left}px`,
                  top: `${fitted.top}px`,
                  width: `${fitted.width}px`,
                  height: `${fitted.height}px`,
                }}
              >
                <img
                  className="wallpaper-crop-image"
                  src={staged.previewDataUrl}
                  alt=""
                  draggable={false}
                  onLoad={(event) => {
                    if (native) return;
                    const el = event.currentTarget;
                    if (el.naturalWidth > 0 && el.naturalHeight > 0) {
                      setImageSize({ width: el.naturalWidth, height: el.naturalHeight });
                      setCrop(computeDefaultWallpaperCrop(el.naturalWidth, el.naturalHeight));
                    }
                  }}
                />
                <div className="wallpaper-crop-mask-clip" aria-hidden="true">
                  <div className="wallpaper-crop-mask-window" style={cropStyle} />
                </div>
                <div
                  role="group"
                  aria-label={t('wallpaperCropRegionLabel')}
                  tabIndex={0}
                  className="wallpaper-crop-selection"
                  data-dialog-arrow-owner="true"
                  data-active={activeDrag ? 'true' : undefined}
                  style={cropStyle}
                  onPointerDown={(event) => beginCropDrag(event, 'move')}
                  onPointerMove={updateCropDrag}
                  onPointerUp={endCropDrag}
                  onPointerCancel={endCropDrag}
                  onKeyDown={onCropKeyDown}
                >
                  <div className="wallpaper-crop-grid" aria-hidden="true">
                    <span className="wallpaper-crop-grid-v" data-pos="1" />
                    <span className="wallpaper-crop-grid-v" data-pos="2" />
                    <span className="wallpaper-crop-grid-h" data-pos="1" />
                    <span className="wallpaper-crop-grid-h" data-pos="2" />
                  </div>
                  {CROP_HANDLES.map((handle) => (
                    <div
                      key={handle}
                      role="presentation"
                      className="wallpaper-crop-handle"
                      data-handle={handle}
                      onPointerDown={(event) => beginCropDrag(event, handle)}
                      onPointerMove={updateCropDrag}
                      onPointerUp={endCropDrag}
                      onPointerCancel={endCropDrag}
                    />
                  ))}
                </div>
              </div>
            </div>
            {error && (
              <div className="wallpaper-stage-error" role="alert">
                {error}
              </div>
            )}
          </div>
        ) : (
          <>
            <button
              ref={dropzoneRef}
              type="button"
              className="wallpaper-dropzone"
              data-dragging={dragging ? 'true' : undefined}
              data-error={error ? 'true' : undefined}
              aria-label={t('wallpaperDropzonePrompt')}
              disabled={busy}
              onClick={() => { void openPicker(); }}
              {...browserDragProps}
            >
              <span className="wallpaper-dropzone-empty" aria-hidden="true">
                <WallpaperDropzoneEmptyArt />
                <span className="wallpaper-dropzone-primary">{t('wallpaperDropzonePrompt')}</span>
              </span>
              {error && (
                <span className="wallpaper-dropzone-error" role="alert">
                  {error}
                </span>
              )}
            </button>

            <div className="wallpaper-modal-hints">
              {t('wallpaperImportHint')}
            </div>
          </>
        )}

        {!native && (
          <input
            ref={fileInputRef}
            type="file"
            accept="image/png,image/jpeg,image/webp,image/heic,image/heif,image/avif"
            hidden
            onChange={onFileInputChange}
          />
        )}
      </div>

      <div className="settings-dialog-actions">
        <button
          ref={cancelBtnRef}
          type="button"
          className="settings-action"
          disabled={busy}
          onClick={handleClose}
        >
          {t('clipboardCancel')}
        </button>
        <button
          type="button"
          className="settings-action wallpaper-confirm-action"
          disabled={!staged || busy}
          onClick={() => { void handleConfirm(); }}
        >
          {t('bookmarkPickerConfirm')}
        </button>
      </div>
    </SettingsDialog>
  );
}

function WallpaperDropzoneEmptyArt() {
  return (
    <svg className="wallpaper-empty-art" viewBox="0 0 78 60" fill="none" aria-hidden="true">
      <rect
        x="10"
        y="9"
        width="38"
        height="30"
        rx="6"
        fill="var(--wp-art-back-fill)"
        stroke="var(--wp-art-back-stroke)"
        strokeWidth="1.2"
      />
      <circle cx="21" cy="19" r="3" fill="var(--wp-art-back-detail)" />
      <path
        d="M14 32L24 23L31 29L36 25L44 33"
        stroke="var(--wp-art-back-detail)"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <rect
        x="30"
        y="21"
        width="38"
        height="30"
        rx="6"
        fill="var(--wp-art-front-fill)"
        stroke="var(--wp-art-front-stroke)"
        strokeWidth="1.3"
      />
      <path
        d="M49 41V30M44.5 34.5L49 30L53.5 34.5M42 43H56"
        stroke="var(--wp-art-front-glyph)"
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
