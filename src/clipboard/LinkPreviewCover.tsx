import { useLayoutEffect, useRef, useState } from 'react';

export function LinkPreviewCover({ src, alt, onError }: { src: string; alt: string; onError: () => void }) {
  const imgRef = useRef<HTMLImageElement>(null);
  const [loaded, setLoaded] = useState(false);

  useLayoutEffect(() => {
    const img = imgRef.current;
    if (img && img.complete && img.naturalWidth > 0) setLoaded(true);
    return () => {
      img?.removeAttribute('src');
    };
  }, [src]);

  return <div className="clipboard-link-preview-stage" data-loaded={loaded ? 'true' : undefined} data-tauri-drag-region="false">
    <img
      ref={imgRef}
      src={src}
      alt={alt}
      decoding="async"
      draggable={false}
      className="clipboard-link-preview-image"
      data-loaded={loaded ? 'true' : undefined}
      onLoad={() => setLoaded(true)}
      onError={onError}
    />
  </div>;
}
