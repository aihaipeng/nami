import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  clearDetailLinkPreviewCache,
  getCachedDetailLinkPreview,
  LINK_PREVIEW_DWELL_MS,
  normalizeLinkPreviewData,
  putCachedDetailLinkPreview,
  type LinkPreviewData,
  type LinkPreviewUpdatedPayload,
} from './linkPreview';
import { MAX_LINK_OR_EMAIL_UTF16, trimClassifyNoise } from './textClassify';

const LINK_PREVIEW_STAGE2_TIMEOUT_MS = 12_000;

export function useDetailLinkPreview({
  active,
  native,
  linkPreviewEnabled,
  isHttpLinkRecord,
  currentId,
  trimmedText,
  translateActive,
}: {
  active: boolean;
  native: boolean;
  linkPreviewEnabled: boolean;
  isHttpLinkRecord: boolean;
  currentId: string | null;
  trimmedText: string | null;
  translateActive: boolean;
}) {
  const [linkPreview, setLinkPreview] = useState<{ key: string; data: LinkPreviewData } | null>(null);
  const [linkPreviewLoading, setLinkPreviewLoading] = useState(false);
  const [linkPreviewImageFailed, setLinkPreviewImageFailed] = useState(false);
  const [linkPreviewCacheEpoch, setLinkPreviewCacheEpoch] = useState(0);

  const resetLinkPreviewState = useCallback(() => {
    setLinkPreview(null);
    setLinkPreviewLoading(false);
    setLinkPreviewImageFailed(false);
  }, []);

  const invalidateLinkPreviewEpoch = useCallback(() => {
    setLinkPreview(null);
    setLinkPreviewLoading(false);
    setLinkPreviewImageFailed(false);
    setLinkPreviewCacheEpoch((value) => value + 1);
  }, []);

  const markLinkPreviewImageFailed = useCallback(() => {
    setLinkPreviewImageFailed(true);
  }, []);

  useEffect(() => {
    if (!linkPreviewEnabled) {
      clearDetailLinkPreviewCache();
      resetLinkPreviewState();
    }
  }, [linkPreviewEnabled, resetLinkPreviewState]);

  const canLoadLinkPreview = active
    && native
    && linkPreviewEnabled
    && isHttpLinkRecord
    && currentId !== null
    && !translateActive;
  const previewUrl = canLoadLinkPreview && trimmedText && trimmedText.length <= MAX_LINK_OR_EMAIL_UTF16
    ? trimmedText : null;
  const linkPreviewKey = previewUrl !== null ? `${linkPreviewCacheEpoch}:${currentId}:${previewUrl}` : null;

  const activeLinkPreviewTargetRef = useRef<{
    key: string;
    recordId: string;
    url: string;
    inFlight: boolean;
    completedByEvent: boolean;
    stage2Timer: number | null;
  } | null>(null);

  useEffect(() => {
    if (!active || !native) return;
    let disposed = false;
    const subscription = listen<LinkPreviewUpdatedPayload>('clipboard_link_preview_updated', ({ payload }) => {
      if (disposed || !payload) return;
      const target = activeLinkPreviewTargetRef.current;
      if (!target || payload.recordId !== target.recordId) return;
      if (payload.originUrl !== undefined
        && (typeof payload.originUrl !== 'string' || trimClassifyNoise(payload.originUrl) !== target.url)) return;
      if (target.stage2Timer !== null) {
        window.clearTimeout(target.stage2Timer);
        target.stage2Timer = null;
      }
      target.inFlight = false;
      target.completedByEvent = true;
      const normalized = normalizeLinkPreviewData(payload, false);
      putCachedDetailLinkPreview(target.key, normalized);
      setLinkPreview({ key: target.key, data: normalized });
      setLinkPreviewLoading(false);
    });
    return () => {
      disposed = true;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [active, native]);

  useEffect(() => {
    setLinkPreviewImageFailed(false);
    if (!linkPreviewKey || currentId === null || previewUrl === null) {
      activeLinkPreviewTargetRef.current = null;
      setLinkPreview(null);
      setLinkPreviewLoading(false);
      return;
    }
    const cached = getCachedDetailLinkPreview(linkPreviewKey);
    if (cached) {
      activeLinkPreviewTargetRef.current = null;
      setLinkPreview({ key: linkPreviewKey, data: cached });
      setLinkPreviewLoading(false);
      return;
    }
    const target = {
      key: linkPreviewKey,
      recordId: currentId,
      url: previewUrl,
      inFlight: false,
      completedByEvent: false,
      stage2Timer: null as number | null,
    };
    activeLinkPreviewTargetRef.current = target;
    setLinkPreview(null);
    setLinkPreviewLoading(false);
    let disposed = false;
    const recordId = currentId;
    const keyAtStart = linkPreviewKey;
    const timer = window.setTimeout(() => {
      if (disposed) return;
      target.inFlight = true;
      setLinkPreviewLoading(true);
      void invoke<LinkPreviewData>('clipboard_link_preview_get', { recordId })
        .then((result) => {
          if (disposed || target.completedByEvent) return;
          const imagePending = Boolean(result?.imagePending);
          const normalized = normalizeLinkPreviewData(result, imagePending);
          setLinkPreview({ key: keyAtStart, data: normalized });
          if (!imagePending) {
            target.inFlight = false;
            putCachedDetailLinkPreview(keyAtStart, normalized);
            setLinkPreviewLoading(false);
          } else {
            target.stage2Timer = window.setTimeout(() => {
              target.stage2Timer = null;
              if (disposed || target.completedByEvent || activeLinkPreviewTargetRef.current !== target) return;
              target.inFlight = false;
              setLinkPreview((prev) => (prev && prev.key === keyAtStart ? { key: keyAtStart, data: { ...prev.data, imagePending: false } } : prev));
              setLinkPreviewLoading(false);
            }, LINK_PREVIEW_STAGE2_TIMEOUT_MS);
          }
        })
        .catch(() => {
          if (!disposed && !target.completedByEvent) {
            target.inFlight = false;
            setLinkPreview(null);
            setLinkPreviewLoading(false);
          }
        });
    }, LINK_PREVIEW_DWELL_MS);
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      if (target.stage2Timer !== null) {
        window.clearTimeout(target.stage2Timer);
        target.stage2Timer = null;
      }
      if (activeLinkPreviewTargetRef.current === target) {
        activeLinkPreviewTargetRef.current = null;
      }
      if (target.inFlight) {
        target.inFlight = false;
        void invoke('clipboard_link_preview_cancel').catch(() => {});
      }
    };
  }, [linkPreviewKey, currentId, previewUrl]);

  const activeLinkPreview = linkPreviewKey && linkPreview?.key === linkPreviewKey ? linkPreview.data : null;
  const activeLinkPreviewImage = activeLinkPreview?.imageUrl && !linkPreviewImageFailed ? activeLinkPreview.imageUrl : null;
  const activeLinkPreviewTitle = activeLinkPreview?.title ?? null;
  const activeLinkPreviewFinalUrl = activeLinkPreview?.finalUrl ?? null;

  return {
    linkPreviewKey,
    activeLinkPreview,
    activeLinkPreviewImage,
    activeLinkPreviewTitle,
    activeLinkPreviewFinalUrl,
    linkPreviewLoading,
    markLinkPreviewImageFailed,
    resetLinkPreviewState,
    invalidateLinkPreviewEpoch,
  };
}
