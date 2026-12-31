import { useId, useState } from 'react';
import { ArrowUpRight, Check, Globe, ShieldCheck } from 'lucide-react';
import type { AppSnapshot, Locale } from '../shared/contracts';
import type { Translate } from '../shared/i18n';
import { keycapLabels, type KeyBinding } from '../shared/shortcuts';
import { AboutBrandLogo } from './AboutBrandLogo';

interface OnboardingViewProps {
  t: Translate;
  snapshot: AppSnapshot;
  native: boolean;
  savingLaunch: boolean;
  onToggleLaunchAtLogin: (enabled: boolean) => Promise<void>;
  onSwitchLocale: (locale: Locale) => Promise<void>;
  onRequestAccessibility: () => Promise<void>;
  onComplete: (openSettingsAfter: boolean) => Promise<void>;
}

function ShortcutKeycaps({
  binding,
  platform,
  t,
}: {
  binding: KeyBinding | null | undefined;
  platform: AppSnapshot['capabilities']['platform'];
  t: Translate;
}) {
  if (!binding) return <span className="onboarding-shortcut-empty">—</span>;
  const labels = keycapLabels(binding, platform === 'macos', t);
  return (
    <span className="onboarding-keycaps" aria-label={labels.join(' ')}>
      {labels.map((label, index) => (
        <kbd key={`${label}-${index}`} className="onboarding-kbd">
          {label}
        </kbd>
      ))}
    </span>
  );
}

export function OnboardingView({
  t,
  snapshot,
  native,
  savingLaunch,
  onToggleLaunchAtLogin,
  onSwitchLocale,
  onRequestAccessibility,
  onComplete,
}: OnboardingViewProps) {
  const [completing, setCompleting] = useState(false);
  const accessibilityTitleId = useId();
  const [requestingAccess, setRequestingAccess] = useState(false);

  const platform = snapshot.capabilities.platform;
  const nextLocale: Locale = snapshot.locale === 'zh-CN' ? 'en' : 'zh-CN';
  const showAccessibility = snapshot.capabilities.accessibilityPermission;
  const showLaunchAtLogin = snapshot.capabilities.launchAtLogin;
  const showQuickSetup = showAccessibility || showLaunchAtLogin;

  async function finish(openSettingsAfter: boolean) {
    if (completing) return;
    setCompleting(true);
    try {
      await onComplete(openSettingsAfter);
    } finally {
      setCompleting(false);
    }
  }

  async function requestAccessibility() {
    if (!native || requestingAccess) return;
    setRequestingAccess(true);
    try {
      await onRequestAccessibility();
    } finally {
      setRequestingAccess(false);
    }
  }

  async function handleLocaleToggle() {
    await onSwitchLocale(nextLocale);
  }

  return (
    <div className="onboarding-view">
      <div className="onboarding-topbar">
        <button
          type="button"
          className="onboarding-locale-btn"
          aria-label={t('interfaceLanguage')}
          onClick={() => void handleLocaleToggle()}
        >
          <Globe size={13} strokeWidth={1.8} aria-hidden="true" />
          <span>{snapshot.locale === 'zh-CN' ? 'English' : '中文'}</span>
        </button>
      </div>

      <div className="onboarding-hero">
        <AboutBrandLogo className="onboarding-brand-logo" />
        <h1 className="onboarding-title">{t('onboardingTitle')}</h1>
        <p className="onboarding-subtitle">{t('onboardingSubtitle')}</p>
      </div>

      <section aria-labelledby="onboarding-shortcuts-heading" className="onboarding-section">
        <h2 id="onboarding-shortcuts-heading" className="settings-section-heading">
          {t('onboardingShortcutsHeading')}
        </h2>
        <div className="settings-group">
          <div className="settings-field onboarding-row">
            <span className="settings-field-content">{t('clipboardOpenHistory')}</span>
            <ShortcutKeycaps binding={snapshot.clipboardBinding} platform={platform} t={t} />
          </div>
          <div className="settings-field onboarding-row">
            <span className="settings-field-content">{t('quickTranslate')}</span>
            <ShortcutKeycaps binding={snapshot.translationPreferences.shortcuts.openTranslation} platform={platform} t={t} />
          </div>
          <div className="settings-field onboarding-row">
            <span className="settings-field-content">{t('screenshotTranslate')}</span>
            <ShortcutKeycaps binding={snapshot.translationPreferences.shortcuts.screenshotTranslation} platform={platform} t={t} />
          </div>
        </div>
      </section>

      {showQuickSetup && (
        <section aria-labelledby="onboarding-setup-heading" className="onboarding-section">
          <h2 id="onboarding-setup-heading" className="settings-section-heading">
            {t('onboardingQuickSetupHeading')}
          </h2>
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
                    disabled={!native || requestingAccess}
                    onClick={() => void requestAccessibility()}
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
          </div>
        </section>
      )}

      <p className="onboarding-privacy">
        <ShieldCheck size={13} strokeWidth={1.8} aria-hidden="true" />
        <span>{t('onboardingPrivacyNote')}</span>
      </p>

      <div className="onboarding-footer">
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
    </div>
  );
}
