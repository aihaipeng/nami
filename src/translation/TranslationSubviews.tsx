import type { Translate } from '../shared/i18n';
import { languageName } from '../shared/languages';
import { screenshotMediaUrl, type ScreenshotSession } from './translationHelpers';

export function TranslationLanguageSummary({
  t,
  source,
  detectedSource,
  sourceSupported,
  sourceLabel,
  primarySupported,
  primaryLabel,
  secondarySupported,
  secondaryLabel,
}: {
  t: Translate;
  source: string;
  detectedSource: string | null;
  sourceSupported: boolean;
  sourceLabel: string;
  primarySupported: boolean;
  primaryLabel: string;
  secondarySupported: boolean;
  secondaryLabel: string;
}) {
  return (
    <div className="translation-language-summary" aria-label={t('settingsLanguages')} data-tauri-drag-region="deep">
      <div className="translation-language-summary-row" data-side="source">
        <span className="translation-language-summary-label">{t('translateMetaSource')}</span>
        <span className="translation-language-summary-pills">
          {source === 'auto' ? (
            <>
              <span className="translation-language-pill" data-tone="auto">{t('autoDetect')}</span>
              {detectedSource && (
                <span className="translation-language-pill" data-tone="detected">{languageName(detectedSource, t)}</span>
              )}
            </>
          ) : (
            <span
              className="translation-language-pill"
              data-tone="detected"
              data-unavailable={!sourceSupported || undefined}
            >{sourceLabel}</span>
          )}
        </span>
      </div>
      <div className="translation-language-summary-row" data-side="primary">
        <span className="translation-language-summary-label">{t('primaryLanguage')}</span>
        <span className="translation-language-summary-pills">
          <span
            className="translation-language-pill"
            data-tone="primary"
            data-unavailable={!primarySupported || undefined}
          >{primaryLabel}</span>
        </span>
      </div>
      <div className="translation-language-summary-row" data-side="secondary">
        <span className="translation-language-summary-label">{t('secondaryLanguage')}</span>
        <span className="translation-language-summary-pills">
          <span
            className="translation-language-pill"
            data-tone="secondary"
            data-unavailable={!secondarySupported || undefined}
          >{secondaryLabel}</span>
        </span>
      </div>
    </div>
  );
}

export function TranslationScreenshotStage({
  screenshot,
  nativeChrome,
  t,
  onEnlarge,
}: {
  screenshot: ScreenshotSession;
  nativeChrome: boolean;
  t: Translate;
  onEnlarge: () => void;
}) {
  const screenshotImg = (
    <img
      src={screenshotMediaUrl(screenshot.id)}
      width={screenshot.width}
      height={screenshot.height}
      decoding="async"
      draggable={false}
      alt={t('clipboardImage')}
    />
  );
  return (
    <div className="translation-screenshot-stage">
      {nativeChrome ? (
        <button
          type="button"
          className="translation-screenshot-trigger"
          data-tauri-drag-region="false"
          aria-label={t('translationScreenshotZoom')}
          onClick={onEnlarge}
        >
          {screenshotImg}
        </button>
      ) : (
        <div className="translation-screenshot-frame" data-tauri-drag-region="false">
          {screenshotImg}
        </div>
      )}
    </div>
  );
}
