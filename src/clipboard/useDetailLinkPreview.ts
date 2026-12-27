import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { DetailLinkPreviewPayload } from './detailViewDescriptors';
import {
  clearDetailLinkPreviewCache,
  DETAIL_RETRY_TTL_SECS,
  getCachedDetailLinkPreview,
  LINK_PREVIEW_LOADING_DELAY_MS,
  normalizeLinkPreviewData,
  putCachedDetailLinkPreview,
  type LinkPreviewData,
  type LinkPreviewUpdatedPayload,
} from './linkPreview';
import { MAX_LINK_OR_EMAIL_UTF16, trimClassifyNoise } from './textClassify';

const RAPID_LINK_SWITCH_MS = 48;
const LINK_PREVIEW_FIRST_STAGE_TIMEOUT_MS = 12_000;
// Leave time for the event to reach the webview after the backend's 15-second deadline.
const LINK_PREVIEW_COVER_TIMEOUT_MS = 16_000;
let nextRequestId = Date.now() * 1000;

export function useDetailLinkPreview({
  active,
  frozen = false,
  native,
  linkPreviewEnabled,
  isHttpLinkRecord,
  currentId,
  trimmedText,
  translateActive,
  initialPreview = null,
}: {
  active: boolean;
  frozen?: boolean;
  native: boolean;
  linkPreviewEnabled: boolean;
  isHttpLinkRecord: boolean;
  currentId: string | null;
  trimmedText: string | null;
  translateActive: boolean;
  initialPreview?: DetailLinkPreviewPayload | null;
}) {
  const [linkPreview, setLinkPreview] = useState<{ key: string; data: LinkPreviewData; imageFailed?: boolean } | null>(null);
  const [loadingKey, setLoadingKey] = useState<string | null>(null);
  const [linkPreviewCacheEpoch, setLinkPreviewCacheEpoch] = useState(0);
  const request = useRef<{
    recordId: string;
    onUpdate: (payload: LinkPreviewUpdatedPayload) => void;
    stop: () => void;
    cacheable: boolean;
  } | null>(null);
  const lastMiss = useRef(-Infinity);
  const listenerReady = useRef<Promise<void> | null>(null);

  const invalidateLinkPreviewEpoch = useCallback(() => {
    request.current?.stop();
    clearDetailLinkPreviewCache();
    setLinkPreviewCacheEpoch((value) => value + 1);
  }, []);

  const invalidateLinkPreviewRecord = useCallback((recordId: string) => {
    if (request.current?.recordId === recordId) request.current.cacheable = false;
  }, []);

  useEffect(() => {
    if (!linkPreviewEnabled) clearDetailLinkPreviewCache();
  }, [linkPreviewEnabled]);

  const previewUrl = active && native && linkPreviewEnabled && isHttpLinkRecord && currentId !== null
    && !translateActive && trimmedText && trimmedText.length <= MAX_LINK_OR_EMAIL_UTF16 ? trimmedText : null;
  const linkPreviewKey = previewUrl !== null ? `${linkPreviewCacheEpoch}:${currentId}:${previewUrl}` : null;
  const canListen = active && !frozen && native && linkPreviewEnabled && !translateActive;
  const hasInitialPreview = initialPreview !== null && initialPreview !== undefined;
  const initialTitle = initialPreview?.title;
  const initialImageUrl = initialPreview?.imageUrl;
  const initialFinalUrl = initialPreview?.finalUrl;
  const initialImagePending = Boolean(initialPreview?.imagePending);
  const initialCacheTtlSecs = initialPreview?.cacheTtlSecs;
  const initialNeedsRefresh = Boolean(initialPreview?.needsRefresh);
  const seededPreview = useMemo(() => {
    if (linkPreviewKey === null || !hasInitialPreview) return null;
    return {
      data: normalizeLinkPreviewData(
        {
          title: initialTitle,
          imageUrl: initialImageUrl,
          finalUrl: initialFinalUrl,
          cacheTtlSecs: initialCacheTtlSecs,
        },
        initialImagePending,
      ),
      needsRefresh: initialNeedsRefresh,
    };
  }, [
    linkPreviewKey,
    hasInitialPreview,
    initialTitle,
    initialImageUrl,
    initialFinalUrl,
    initialImagePending,
    initialCacheTtlSecs,
    initialNeedsRefresh,
  ]);

  useEffect(() => {
    if (!canListen) return;
    let disposed = false;
    const subscription = listen<LinkPreviewUpdatedPayload>('clipboard_link_preview_updated', ({ payload }) => {
      if (!disposed && payload) request.current?.onUpdate(payload);
    });
    listenerReady.current = subscription.then(() => {}, () => {});
    return () => {
      disposed = true;
      listenerReady.current = null;
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [canListen]);

  useEffect(() => {
    setLoadingKey(null);
    if (frozen) return;
    if (linkPreviewKey === null || currentId === null || previewUrl === null) {
      setLinkPreview(null);
      return;
    }
    const key = linkPreviewKey;
    const publish = (data: LinkPreviewData) => {
      setLinkPreview((prev) => {
        const imageFailed = prev?.key === key && prev.data.imageUrl === data.imageUrl && prev.imageFailed;
        if (prev?.key === key && prev.data === data && prev.imageFailed === imageFailed) return prev;
        return { key, data, imageFailed };
      });
    };
    const cached = getCachedDetailLinkPreview(key);
    if (cached) {
      publish(cached);
      return;
    }
    if (seededPreview && !seededPreview.needsRefresh) {
      putCachedDetailLinkPreview(key, seededPreview.data);
      publish(seededPreview.data);
      return;
    }
    if (seededPreview) {
      publish(seededPreview.data);
    } else {
      setLinkPreview(null);
    }
    const recordId = currentId;
    const requestId = ++nextRequestId;
    let phase: 'waiting' | 'first' | 'cover' | 'done' | 'stopped' = 'waiting';
    let coverPending: LinkPreviewData | undefined = seededPreview?.data;
    let sendTimer: number | undefined;
    let loadingTimer: number | undefined;
    let deadline: number | undefined;
    const clearTimers = () => {
      window.clearTimeout(sendTimer);
      window.clearTimeout(loadingTimer);
      window.clearTimeout(deadline);
    };
    const finish = (data: LinkPreviewData) => {
      clearTimers();
      phase = 'done';
      if (target.cacheable) putCachedDetailLinkPreview(key, data);
      publish(data);
      setLoadingKey(null);
    };
    const cancel = () => { void invoke('clipboard_link_preview_cancel', { requestId }).catch(() => {}); };
    const target = {
      recordId,
      cacheable: true,
      stop: () => {
        clearTimers();
        if (phase === 'first' || phase === 'cover') cancel();
        phase = 'stopped';
        if (request.current === target) request.current = null;
      },
      onUpdate: (payload: LinkPreviewUpdatedPayload) => {
        if (phase === 'waiting' || phase === 'stopped' || payload.recordId !== recordId) return;
        if (payload.requestId !== undefined && payload.requestId !== requestId) return;
        if (payload.originUrl !== undefined
          && (typeof payload.originUrl !== 'string' || trimClassifyNoise(payload.originUrl) !== previewUrl)) return;
        finish(normalizeLinkPreviewData(payload));
      },
    };
    request.current = target;

    const timeout = () => {
      const started = phase !== 'waiting';
      const data = normalizeLinkPreviewData({
        ...coverPending,
        cacheTtlSecs: Math.min(coverPending?.cacheTtlSecs ?? DETAIL_RETRY_TTL_SECS, DETAIL_RETRY_TTL_SECS),
      });
      finish(data);
      if (started) cancel();
      phase = 'stopped';
    };
    loadingTimer = window.setTimeout(() => setLoadingKey(key), LINK_PREVIEW_LOADING_DELAY_MS);
    deadline = window.setTimeout(timeout, LINK_PREVIEW_FIRST_STAGE_TIMEOUT_MS);
    const send = async () => {
      await listenerReady.current;
      if (phase !== 'waiting') return;
      phase = 'first';
      try {
        const result = await invoke<LinkPreviewData>('clipboard_link_preview_get', { recordId, requestId });
        if (phase !== 'first') return;
        const data = normalizeLinkPreviewData(result, Boolean(result?.imagePending));
        if (data.imagePending) {
          clearTimers();
          phase = 'cover';
          coverPending = data;
          publish(data);
          setLoadingKey(key);
          deadline = window.setTimeout(timeout, LINK_PREVIEW_COVER_TIMEOUT_MS);
        } else {
          finish(data);
        }
      } catch {
        if (phase === 'first') {
          finish(normalizeLinkPreviewData({ ...coverPending, cacheTtlSecs: DETAIL_RETRY_TTL_SECS }));
          phase = 'stopped';
        }
      }
    };
    // The first miss and all cache hits stay immediate; skip intermediate keyboard selections.
    const now = performance.now();
    if (now - lastMiss.current < RAPID_LINK_SWITCH_MS) {
      sendTimer = window.setTimeout(() => void send(), RAPID_LINK_SWITCH_MS);
    } else {
      void send();
    }
    lastMiss.current = now;
    return target.stop;
  }, [linkPreviewKey, currentId, previewUrl, seededPreview, frozen]);

  let activePreview: { key: string; data: LinkPreviewData; imageFailed?: boolean } | null = null;
  if (linkPreviewKey) {
    if (linkPreview?.key === linkPreviewKey) {
      activePreview = linkPreview;
    } else {
      const immediate = getCachedDetailLinkPreview(linkPreviewKey) ?? seededPreview?.data ?? null;
      if (immediate) activePreview = { key: linkPreviewKey, data: immediate };
    }
  }
  const activeLinkPreview = activePreview?.data ?? null;
  const activeLinkPreviewImage = activePreview?.imageFailed ? null : activeLinkPreview?.imageUrl ?? null;
  const markLinkPreviewImageFailed = useCallback(() => {
    if (!linkPreviewKey || !activeLinkPreview || !activeLinkPreviewImage) return;
    setLinkPreview((prev) => {
      const base = prev?.key === linkPreviewKey ? prev.data : activeLinkPreview;
      if (base.imageUrl !== activeLinkPreviewImage) return prev;
      return { key: linkPreviewKey, data: base, imageFailed: true };
    });
  }, [linkPreviewKey, activeLinkPreview, activeLinkPreviewImage]);

  return {
    linkPreviewKey,
    activeLinkPreview,
    activeLinkPreviewImage,
    activeLinkPreviewTitle: activeLinkPreview?.title ?? null,
    activeLinkPreviewFinalUrl: activeLinkPreview?.finalUrl ?? null,
    linkPreviewLoading: loadingKey !== null && loadingKey === linkPreviewKey,
    markLinkPreviewImageFailed,
    invalidateLinkPreviewEpoch,
    invalidateLinkPreviewRecord,
  };
}
