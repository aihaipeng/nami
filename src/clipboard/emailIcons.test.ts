import { describe, expect, it } from 'vitest';
import {
  DEFAULT_EMAIL_ICON_SPEC,
  EMAIL_ICON_SPECS,
  resolveEmailIconSpec,
  resolveEmailProvider,
  resolveEmailProviderLabel,
  type EmailProviderId,
} from './emailIcons';

describe('email provider icon mapping', () => {
  it('resolves all 11 mainstream providers and their official aliases in O(1)', () => {
    const cases: Array<[string, EmailProviderId]> = [
      ['gmail.com', 'gmail'],
      ['googlemail.com', 'gmail'],
      ['icloud.com', 'icloud'],
      ['me.com', 'icloud'],
      ['mac.com', 'icloud'],
      ['outlook.com', 'outlook'],
      ['hotmail.com', 'outlook'],
      ['live.com', 'outlook'],
      ['msn.com', 'outlook'],
      ['outlook.cn', 'outlook'],
      ['hotmail.co.uk', 'outlook'],
      ['qq.com', 'qq'],
      ['vip.qq.com', 'qq'],
      ['foxmail.com', 'qq'],
      ['163.com', 'netease'],
      ['126.com', 'netease'],
      ['yeah.net', 'netease'],
      ['vip.163.com', 'netease'],
      ['vip.126.com', 'netease'],
      ['188.com', 'netease'],
      ['yahoo.com', 'yahoo'],
      ['ymail.com', 'yahoo'],
      ['rocketmail.com', 'yahoo'],
      ['yahoo.co.jp', 'yahoo'],
      ['yahoo.co.uk', 'yahoo'],
      ['proton.me', 'proton'],
      ['protonmail.com', 'proton'],
      ['protonmail.ch', 'proton'],
      ['pm.me', 'proton'],
      ['mail.ru', 'mailru'],
      ['bk.ru', 'mailru'],
      ['inbox.ru', 'mailru'],
      ['list.ru', 'mailru'],
      ['yandex.ru', 'yandex'],
      ['yandex.com', 'yandex'],
      ['ya.ru', 'yandex'],
      ['zoho.com', 'zoho'],
      ['zohomail.com', 'zoho'],
      ['zohomail.com.cn', 'zoho'],
      ['gmx.com', 'gmx'],
      ['gmx.de', 'gmx'],
      ['gmx.net', 'gmx'],
    ];

    for (const [domain, expected] of cases) {
      expect(resolveEmailProvider(domain), domain).toBe(expected);
      const spec = resolveEmailIconSpec(domain);
      expect(spec).toBe(EMAIL_ICON_SPECS[expected]);
      expect(spec.provider).toBe(expected);
      expect(spec.src.length).toBeGreaterThan(0);
    }
  });

  it('matches domains case-insensitively without mutating cached specs', () => {
    expect(resolveEmailProvider('GMAIL.COM')).toBe('gmail');
    expect(resolveEmailProvider('Outlook.Com')).toBe('outlook');
    expect(resolveEmailProvider('Vip.QQ.Com')).toBe('qq');
    expect(resolveEmailIconSpec('ICLOUD.COM')).toBe(EMAIL_ICON_SPECS.icloud);
  });

  it('falls back to the frozen default icon spec for unknown, custom, or spoofed domains', () => {
    const unknown = [
      null,
      undefined,
      '',
      'example.com',
      'company.io',
      'fake-gmail.com',
      'sub.gmail.com',
      'mail.outlook.com',
      'myqq.com',
      'not163.com',
      'proton.com',
    ];

    for (const domain of unknown) {
      expect(resolveEmailProvider(domain), String(domain)).toBeNull();
      expect(resolveEmailIconSpec(domain), String(domain)).toBe(DEFAULT_EMAIL_ICON_SPEC);
    }
    expect(DEFAULT_EMAIL_ICON_SPEC.provider).toBeNull();
    expect(DEFAULT_EMAIL_ICON_SPEC.badge).toBe(false);
    expect(DEFAULT_EMAIL_ICON_SPEC.src.length).toBeGreaterThan(0);

    const uniqueSources = new Set([
      DEFAULT_EMAIL_ICON_SPEC.src,
      ...Object.values(EMAIL_ICON_SPECS).map((spec) => spec.src),
    ]);
    expect(uniqueSources.size).toBe(12);
  });

  it('returns localized provider display names and null for unknown domains', () => {
    expect(resolveEmailProviderLabel('gmail.com', 'en')).toBe('Gmail');
    expect(resolveEmailProviderLabel('gmail.com', 'zh-CN')).toBe('Gmail');
    expect(resolveEmailProviderLabel('me.com', 'en')).toBe('iCloud Mail');
    expect(resolveEmailProviderLabel('me.com', 'zh-CN')).toBe('iCloud 邮箱');
    expect(resolveEmailProviderLabel('foxmail.com', 'en')).toBe('QQ Mail');
    expect(resolveEmailProviderLabel('foxmail.com', 'zh-CN')).toBe('QQ 邮箱');
    expect(resolveEmailProviderLabel('yeah.net', 'en')).toBe('NetEase Mail');
    expect(resolveEmailProviderLabel('yeah.net', 'zh-CN')).toBe('网易邮箱');
    expect(resolveEmailProviderLabel('HOTMAIL.COM', 'zh-CN')).toBe('Outlook');
    expect(resolveEmailProviderLabel('example.com', 'zh-CN')).toBeNull();
    expect(resolveEmailProviderLabel(null, 'en')).toBeNull();
  });
});
