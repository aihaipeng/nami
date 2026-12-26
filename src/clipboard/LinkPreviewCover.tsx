import { useLayoutEffect, useRef, useState, type CSSProperties } from 'react';
import { getCachedLinkPreviewCoverSize, putCachedLinkPreviewCoverSize } from './linkPreview';

const MAX_COVER_STAGE_HEIGHT_PX = 216;

export function LinkPreviewCover({ src, alt, onError }: { src: string; alt: string; onError: () => void }) {
  const imgRef = useRef<HTMLImageElement>(null);
  const knownSize = getCachedLinkPreviewCoverSize(src);
  const [loaded, setLoaded] = useState(false);

  const markImageLoaded = (img: HTMLImageElement) => {
    if (img.naturalWidth > 0 && img.naturalHeight > 0) {
      putCachedLinkPreviewCoverSize(src, img.naturalWidth, img.naturalHeight);
    }
    setLoaded(true);
  };

  useLayoutEffect(() => {
    const img = imgRef.current;
    if (img && img.complete && img.naturalWidth > 0) markImageLoaded(img);
    return () => {
      img?.removeAttribute('src');
    };
  }, [src]);

  const stageStyle: CSSProperties | undefined = !loaded && knownSize
    ? {
      aspectRatio: `${knownSize.width} / ${knownSize.height}`,
      maxHeight: `${Math.min(MAX_COVER_STAGE_HEIGHT_PX, knownSize.height)}px`,
    }
    : undefined;

  return <div
    className="clipboard-link-preview-stage"
    data-loaded={loaded ? 'true' : undefined}
    style={stageStyle}
    data-tauri-drag-region="false"
  >
    <img
      ref={imgRef}
      src={src}
      alt={alt}
      width={knownSize?.width}
      height={knownSize?.height}
      decoding="async"
      draggable={false}
      className="clipboard-link-preview-image"
      data-loaded={loaded ? 'true' : undefined}
      onLoad={(event) => markImageLoaded(event.currentTarget)}
      onError={onError}
    />
  </div>;
}
