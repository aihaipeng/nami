import { useEffect, useId, useState } from 'react';
import {
  ArrowUpRight,
  Check,
  ClipboardList,
  Globe,
  Languages,
  PanelBottom,
  ShieldCheck,
  Sparkles,
} from 'lucide-react';
import { hasGlobalShortcuts, translationShortcutEnabled, type AppSnapshot, type Locale } from '../shared/contracts';
import type { MessageKey, Translate } from '../shared/i18n';
import { isBindingInShortcutErrors, shortcutTitles } from '../shared/shortcuts';
import { AboutBrandLogo } from './AboutBrandLogo';
import { formatShortcutErrorMessage } from './HotKeySettings';
import { SettingsWarningBanner } from './SettingsField';
import {
  ShortcutCapture,
  ShortcutRow,
  useGlobalShortcutRecorder,
  type TranslationGlobalAction,
} from './ShortcutCapture';

interface OnboardingViewProps {
  t: Translate;
  snapshot: AppSnapshot;
  native: boolean;
  savingLaunch: boolean;
  onToggleLaunchAtLogin: (enabled: boolean) => Promise<void>;
  onSwitchLocale: (locale: Locale) => Promise<void>;
  onRequestAccessibility: () => Promise<void>;
  onRequestScreenRecording: () => Promise<void>;
  onComplete: (openSettingsAfter: boolean) => Promise<void>;
}

type OnboardingStep = 0 | 1 | 2;

const STEP_LABEL_KEYS: readonly MessageKey[] = [
  'onboardingStepWelcome',
  'onboardingStepShortcuts',
  'onboardingStepSetup',
];

export function OnboardingView({
  t,
  snapshot,
  native,
  savingLaunch,
  onToggleLaunchAtLogin,
  onSwitchLocale,
  onRequestAccessibility,
  onRequestScreenRecording,
  onComplete,
}: OnboardingViewProps) {
  const [step, setStep] = useState<OnboardingStep>(0);
  const [completing, setCompleting] = useState(false);
  const accessibilityTitleId = useId();
  const screenRecordingTitleId = useId();
  const [requestingPermission, setRequestingPermission] = useState<'accessibility' | 'screenRecording' | null>(null);
  const recorder = useGlobalShortcutRecorder({ snapshot, native, t });

  const { macos, canRecordClipboard } = recorder;
  const nextLocale: Locale = snapshot.locale === 'zh-CN' ? 'en' : 'zh-CN';
  const showAccessibility = snapshot.capabilities.accessibilityPermission;
  const showScreenRecording = snapshot.capabilities.screenRecordingPermission;
  const showLaunchAtLogin = snapshot.capabilities.launchAtLogin;
  const shortcutsDisabled = snapshot.shortcutsDisabled;
  const hasShortcutErrors = !shortcutsDisabled && snapshot.shortcutErrors.length > 0;
  const shortcutErrorMessage = formatShortcutErrorMessage(
    snapshot.shortcutErrors,
    snapshot.showInMenuBar,
    macos,
    t,
  );
  const canUseQuickTranslateShortcut = hasGlobalShortcuts(snapshot.capabilities);
  const canUseScreenshotTranslation = snapshot.capabilities.screenshotTranslation;
  const preferences = snapshot.translationPreferences;

  useEffect(() => {
    if (step !== 1 && recorder.recording) {
      recorder.setRecording(null);
    }
  }, [step, recorder]);

  async function finish(openSettingsAfter: boolean) {
    if (completing) return;
    setCompleting(true);
    try {
      await onComplete(openSettingsAfter);
    } finally {
      setCompleting(false);
    }
  }

  async function requestPermission(kind: 'accessibility' | 'screenRecording') {
    if (!native || requestingPermission !== null) return;
    setRequestingPermission(kind);
    try {
      if (kind === 'accessibility') {
        await onRequestAccessibility();
      } else {
        await onRequestScreenRecording();
      }
    } finally {
      setRequestingPermission(null);
    }
  }

  function renderTranslationRow(action: TranslationGlobalAction, supported: boolean) {
    const title = t(shortcutTitles[action]);
    const unavailable = snapshot.storageError
      ? t('storageUnavailable')
      : supported
        ? undefined
        : t('platformUnavailable');
    const active = translationShortcutEnabled(preferences, action);
    const dimmed = (!unavailable && !active) || (!unavailable && shortcutsDisabled);
    const binding = preferences.shortcuts[action];
    const hasRowConflict = hasShortcutErrors
      && !unavailable
      && !dimmed
      && isBindingInShortcutErrors(binding, snapshot.shortcutErrors);
    return (
      <div className="settings-search-row" key={action} data-setting-key={`onboarding.shortcuts.${action}`}>
        <ShortcutRow
          title={title}
          conflict={hasRowConflict}
          conflictText={t('shortcutRowConflictHint')}
          label={t('shortcutActionAriaLabel').replace('{action}', title)}
          binding={binding}
          macos={macos}
          unavailable={unavailable}
          dimmed={dimmed}
          recording={recorder.recording?.domain === 'translation' && recorder.recording.action === action}
          saving={recorder.savingTranslation === action}
          onToggle={() => recorder.toggleRecorder({ domain: 'translation', action })}
          onClear={() => void recorder.saveTranslation(action, null)}
          t={t}
        />
      </div>
    );
  }

  const isRecording = Boolean(recorder.recording);

  return (
    <div className="onboarding-view">
      <div className="onboarding-topbar">
        <nav className="onboarding-steps" aria-label={t('onboardingTitle')}>
          {STEP_LABEL_KEYS.map((labelKey, index) => {
            const stepIndex = index as OnboardingStep;
            const current = step === stepIndex;
            const completed = step > stepIndex;
            const showConflictDot = stepIndex === 1 && hasShortcutErrors;
            return (
              <button
                key={labelKey}
                type="button"
                className="onboarding-step-btn"
                data-state={current ? 'current' : completed ? 'completed' : 'upcoming'}
                aria-current={current ? 'step' : undefined}
                disabled={isRecording}
                onClick={() => setStep(stepIndex)}
              >
                <span className="onboarding-step-num" aria-hidden="true">
                  {completed ? <Check size={10} strokeWidth={2.5} /> : index + 1}
                </span>
                <span>{t(labelKey)}</span>
                {showConflictDot && <span className="onboarding-step-dot" aria-hidden="true" />}
              </button>
            );
          })}
        </nav>

        <button
          type="button"
          className="onboarding-locale-btn"
          aria-label={t('interfaceLanguage')}
          onClick={() => void onSwitchLocale(nextLocale)}
        >
          <Globe size={13} strokeWidth={1.8} aria-hidden="true" />
          <span>{snapshot.locale === 'zh-CN' ? 'English' : '中文'}</span>
        </button>
      </div>

      <div key={step} className="onboarding-step-panel" data-step={step}>
        {step === 0 && (
          <>
            <div className="onboarding-hero">
              <AboutBrandLogo className="onboarding-brand-logo" />
              <h1 className="onboarding-title">{t('onboardingTitle')}</h1>
              <p className="onboarding-subtitle">{t('onboardingSubtitle')}</p>
            </div>

            <div className="settings-group onboarding-feature-list">
              <div className="settings-field onboarding-feature-row">
                <span className="onboarding-feature-icon" aria-hidden="true">
                  <ClipboardList size={15} strokeWidth={1.8} />
                </span>
                <div className="onboarding-field-stack">
                  <span className="onboarding-field-title">{t('onboardingFeatureHistoryTitle')}</span>
                  <span className="onboarding-field-desc">{t('onboardingFeatureHistoryDesc')}</span>
                </div>
              </div>
              <div className="settings-field onboarding-feature-row">
                <span className="onboarding-feature-icon" aria-hidden="true">
                  <Sparkles size={15} strokeWidth={1.8} />
                </span>
                <div className="onboarding-field-stack">
                  <span className="onboarding-field-title">{t('onboardingFeaturePreviewTitle')}</span>
                  <span className="onboarding-field-desc">{t('onboardingFeaturePreviewDesc')}</span>
                </div>
              </div>
              <div className="settings-field onboarding-feature-row">
                <span className="onboarding-feature-icon" aria-hidden="true">
                  <Languages size={15} strokeWidth={1.8} />
                </span>
                <div className="onboarding-field-stack">
                  <span className="onboarding-field-title">{t('onboardingFeatureTranslateTitle')}</span>
                  <span className="onboarding-field-desc">{t('onboardingFeatureTranslateDesc')}</span>
                </div>
              </div>
            </div>
          </>
        )}

        {step === 1 && (
          <section aria-labelledby="onboarding-shortcuts-heading" className="onboarding-section">
            <div className="onboarding-step-header">
              <h1 id="onboarding-shortcuts-heading" className="onboarding-step-title">
                {t('onboardingShortcutsHeading')}
              </h1>
              <p className="onboarding-subtitle">{t('onboardingShortcutsSubtitle')}</p>
            </div>

            {hasShortcutErrors ? (
              <SettingsWarningBanner role="alert" message={shortcutErrorMessage} standalone />
            ) : native && hasGlobalShortcuts(snapshot.capabilities) && !shortcutsDisabled ? (
              <div className="onboarding-shortcuts-ok" role="status">
                <Check size={13} strokeWidth={2.3} aria-hidden="true" />
                <span>{t('onboardingShortcutsReady')}</span>
              </div>
            ) : null}

            <div className="settings-group hotkey-group" role="group" aria-labelledby="onboarding-shortcuts-heading">
              <div className="settings-search-row" data-setting-key="onboarding.shortcuts.globalClipboard">
                <ShortcutRow
                  title={t('clipboardOpenHistory')}
                  conflict={hasShortcutErrors && canRecordClipboard && isBindingInShortcutErrors(snapshot.clipboardBinding, snapshot.shortcutErrors)}
                  conflictText={t('shortcutRowConflictHint')}
                  label={t('shortcutActionAriaLabel').replace('{action}', t('clipboardOpenHistory'))}
                  unavailable={canRecordClipboard ? undefined : t(snapshot.storageError ? 'storageUnavailable' : 'platformUnavailable')}
                  dimmed={canRecordClipboard && shortcutsDisabled}
                  binding={snapshot.clipboardBinding}
                  macos={macos}
                  recording={recorder.recording?.domain === 'clipboard'}
                  saving={recorder.savingClipboard}
                  onToggle={() => recorder.toggleRecorder({ domain: 'clipboard' })}
                  onClear={() => void recorder.saveClipboard(null)}
                  t={t}
                />
              </div>
              {renderTranslationRow('openTranslation', canUseQuickTranslateShortcut)}
              {renderTranslationRow('screenshotTranslation', canUseScreenshotTranslation)}
            </div>

            {recorder.recording && recorder.canCapture && (
              <ShortcutCapture
                onCancel={() => recorder.setRecording(null)}
                onCommit={recorder.commitRecording}
              />
            )}
          </section>
        )}

        {step === 2 && (
          <section aria-labelledby="onboarding-setup-heading" className="onboarding-section">
            <div className="onboarding-step-header">
              <h1 id="onboarding-setup-heading" className="onboarding-step-title">
                {t('onboardingQuickSetupHeading')}
              </h1>
              <p className="onboarding-subtitle">{t('onboardingSetupSubtitle')}</p>
            </div>

            <div className="settings-group">
              {showAccessibility && (
                <div className="settings-field onboarding-row">
                  <div className="onboarding-field-stack">
                    <span id={accessibilityTitleId} className="onboarding-field-title">{t('accessibility')}</span>
                    <span className="onboarding-field-desc">{t('onboardingAccessibilityDesc')}</span>
                  </div>
                  {snapshot.accessibility ? (
                    <span className="settings-perm-pill" data-state="granted">
                      <Check aria-hidden="true" />
                      <span>{t('granted')}</span>
                    </span>
                  ) : (
                    <button
                      type="button"
                      className="settings-perm-pill settings-perm-action"
                      data-state="action"
                      aria-describedby={accessibilityTitleId}
                      disabled={!native || requestingPermission !== null}
                      onClick={() => void requestPermission('accessibility')}
                    >
                      <ArrowUpRight aria-hidden="true" />
                      <span>{t('requestPermission')}</span>
                    </button>
                  )}
                </div>
              )}

              {showScreenRecording && (
                <div className="settings-field onboarding-row">
                  <div className="onboarding-field-stack">
                    <span id={screenRecordingTitleId} className="onboarding-field-title">{t('screenRecording')}</span>
                    <span className="onboarding-field-desc">{t('onboardingScreenRecordingDesc')}</span>
                  </div>
                  {snapshot.screenRecording ? (
                    <span className="settings-perm-pill" data-state="granted">
                      <Check aria-hidden="true" />
                      <span>{t('granted')}</span>
                    </span>
                  ) : (
                    <button
                      type="button"
                      className="settings-perm-pill settings-perm-action"
                      data-state="action"
                      aria-describedby={screenRecordingTitleId}
                      disabled={!native || requestingPermission !== null}
                      onClick={() => void requestPermission('screenRecording')}
                    >
                      <ArrowUpRight aria-hidden="true" />
                      <span>{t('requestPermission')}</span>
                    </button>
                  )}
                </div>
              )}

              {showLaunchAtLogin && (
                <label className="settings-field onboarding-row">
                  <div className="onboarding-field-stack">
                    <span className="onboarding-field-title">{t('launchAtLogin')}</span>
                    <span className="onboarding-field-desc">{t('onboardingLaunchAtLoginDesc')}</span>
                  </div>
                  <input
                    type="checkbox"
                    role="switch"
                    className="settings-checkbox"
                    checked={snapshot.launchAtLogin}
                    disabled={!native || savingLaunch}
                    onChange={(event) => void onToggleLaunchAtLogin(event.target.checked)}
                  />
                </label>
              )}

              {!macos && (
                <div className="settings-field onboarding-feature-row">
                  <span className="onboarding-feature-icon" aria-hidden="true">
                    <PanelBottom size={15} strokeWidth={1.8} />
                  </span>
                  <div className="onboarding-field-stack">
                    <span className="onboarding-field-title">{t('onboardingWindowsTrayTitle')}</span>
                    <span className="onboarding-field-desc">{t('onboardingWindowsTrayDesc')}</span>
                  </div>
                </div>
              )}
            </div>

            <p className="onboarding-privacy">
              <ShieldCheck size={13} strokeWidth={1.8} aria-hidden="true" />
              <span>{t('onboardingPrivacyNote')}</span>
            </p>
          </section>
        )}
      </div>

      <div className="onboarding-footer">
        {step === 0 ? (
          <>
            <button
              type="button"
              className="onboarding-secondary-btn"
              disabled={completing}
              onClick={() => void finish(false)}
            >
              {t('onboardingSkip')}
            </button>
            <button
              type="button"
              className="onboarding-primary-btn"
              onClick={() => setStep(1)}
            >
              {t('onboardingNext')}
            </button>
          </>
        ) : step === 1 ? (
          <>
            <button
              type="button"
              className="onboarding-secondary-btn"
              disabled={isRecording}
              onClick={() => setStep(0)}
            >
              {t('onboardingBack')}
            </button>
            <button
              type="button"
              className="onboarding-primary-btn"
              disabled={isRecording}
              onClick={() => setStep(2)}
            >
              {t('onboardingNext')}
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              className="onboarding-secondary-btn"
              disabled={completing}
              onClick={() => setStep(1)}
            >
              {t('onboardingBack')}
            </button>
            <div className="onboarding-footer-actions">
              <button
                type="button"
                className="onboarding-secondary-btn"
                disabled={completing}
                onClick={() => void finish(true)}
              >
                {t('onboardingOpenSettings')}
              </button>
              <button
                type="button"
                className="onboarding-primary-btn"
                disabled={completing}
                onClick={() => void finish(false)}
              >
                {t('onboardingGetStarted')}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
