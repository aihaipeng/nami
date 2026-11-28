import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { SpeechState, SpeechTab, TranslationScope } from './contracts';

export const IDLE_SPEECH: SpeechState = { speaking: false, scope: null, recordId: null, tab: null };

export function isSpeakableLanguage(code: string | null | undefined): code is string {
  if (!code) return false;
  const trimmed = code.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  return lower !== 'auto' && lower !== 'mul' && lower !== 'und' && lower !== 'none';
}

const VOICE_FOCUS_REFRESH_MS = 30_000;

export function useSpeechPlayback({
  native,
  enabled,
  active,
}: {
  native: boolean;
  enabled: boolean;
  active: boolean;
}) {
  const [speechState, setSpeechState] = useState<SpeechState>(IDLE_SPEECH);
  const [voiceRefreshSeq, setVoiceRefreshSeq] = useState(0);
  const speechGeneration = useRef(0);
  const speechPending = useRef(false);
  const speakingRef = useRef(false);
  const blurredAt = useRef<number | null>(null);

  speakingRef.current = speechState.speaking || speechPending.current;

  const stopSpeech = useCallback(() => {
    ++speechGeneration.current;
    speechPending.current = false;
    setSpeechState(IDLE_SPEECH);
    if (native && enabled && speakingRef.current) {
      speakingRef.current = false;
      void invoke('speech_stop').catch(() => {});
    }
  }, [native, enabled]);

  useEffect(() => {
    if (!active) stopSpeech();
  }, [active, stopSpeech]);

  useEffect(() => () => {
    ++speechGeneration.current;
    if (native && enabled && speakingRef.current) {
      speakingRef.current = false;
      void invoke('speech_stop').catch(() => {});
    }
  }, [native, enabled]);

  useEffect(() => {
    if (!native || !enabled || !active) return;
    let disposed = false;
    const remove = listen<SpeechState>('speech_state_changed', ({ payload }) => {
      if (disposed) return;
      if (!payload.speaking) {
        ++speechGeneration.current;
        speechPending.current = false;
        speakingRef.current = false;
      }
      setSpeechState(payload);
    });
    const onBlur = () => { blurredAt.current = Date.now(); };
    const onFocus = () => {
      const awaySince = blurredAt.current;
      blurredAt.current = null;
      if (awaySince !== null && Date.now() - awaySince >= VOICE_FOCUS_REFRESH_MS) {
        setVoiceRefreshSeq((seq) => seq + 1);
      }
    };
    window.addEventListener('blur', onBlur);
    window.addEventListener('focus', onFocus);
    return () => {
      disposed = true;
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('focus', onFocus);
      void remove.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [native, enabled, active]);

  const speak = useCallback(async ({
    text,
    language,
    scope,
    recordId,
    tab,
  }: {
    text: string;
    language: string;
    scope: TranslationScope;
    recordId: string | null;
    tab: SpeechTab;
  }) => {
    if (!native || !enabled || !isSpeakableLanguage(language) || speechPending.current) return;
    const generation = ++speechGeneration.current;
    speechPending.current = true;
    speakingRef.current = true;
    try {
      const next = await invoke<SpeechState>('speech_speak', {
        text,
        language,
        scope,
        recordId,
        tab,
      });
      if (speechGeneration.current === generation) {
        speechPending.current = false;
        setSpeechState(next);
      }
    } catch (error) {
      if (speechGeneration.current === generation) {
        speechPending.current = false;
        speakingRef.current = false;
        setSpeechState(IDLE_SPEECH);
      }
      if (String(error).includes('speech_unavailable')) {
        setVoiceRefreshSeq((seq) => seq + 1);
      }
    }
  }, [native, enabled]);

  return { speechState, voiceRefreshSeq, stopSpeech, speak };
}
