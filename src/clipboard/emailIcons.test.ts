import { describe, expect, it } from 'vitest';
import builtinSiteHostEntries from '../shared/builtinSiteHosts.json';
import { resolveBuiltinSite } from './builtinSite';
import {
  DEFAULT_EMAIL_ICON_SPEC,
  EMAIL_ICON_SPECS,
  resolveEmailIconSpec,
  resolveEmailProvider,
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
      ['myyahoo.com', 'yahoo'],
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
    expect(DEFAULT_EMAIL_ICON_SPEC.src.length).toBeGreaterThan(0);

    const uniqueSources = new Set([
      DEFAULT_EMAIL_ICON_SPEC.src,
      ...Object.values(EMAIL_ICON_SPECS).map((spec) => spec.src),
    ]);
    expect(uniqueSources.size).toBe(12);
  });

  it('keeps builtinSiteHosts.json email entries consistent with EMAIL_ICON_SPECS and matches mainstream webmail hosts case-insensitively', () => {
    for (const entry of builtinSiteHostEntries) {
      if (entry.kind !== 'email') continue;
      const spec = EMAIL_ICON_SPECS[entry.id as EmailProviderId];
      expect(spec, `missing EMAIL_ICON_SPECS entry for ${entry.id}`).toBeDefined();
      expect(spec.provider).toBe(entry.id);
      expect(spec.src.length).toBeGreaterThan(0);
    }

    const webmailCases: Array<[string, EmailProviderId]> = [
      ['mail.google.com', 'gmail'],
      ['Mail.Google.Com', 'gmail'],
      ['gmail.com', 'gmail'],
      ['GMAIL.COM', 'gmail'],
      ['www.gmail.com', 'gmail'],
      ['outlook.com', 'outlook'],
      ['www.outlook.com', 'outlook'],
      ['outlook.cloud.microsoft', 'outlook'],
      ['foxmail.com', 'qq'],
      ['www.foxmail.com', 'qq'],
      ['126.com', 'netease'],
      ['www.126.com', 'netease'],
      ['yeah.net', 'netease'],
      ['www.yeah.net', 'netease'],
      ['vip.163.com', 'netease'],
      ['vip.126.com', 'netease'],
      ['qiye.163.com', 'netease'],
      ['mail.yahoo.co.jp', 'yahoo'],
      ['mail.zoho.com', 'zoho'],
      ['e.mail.ru', 'mailru'],
      ['www.gmx.com', 'gmx'],
      ['www.gmx.de', 'gmx'],
    ];
    for (const [host, provider] of webmailCases) {
      expect(resolveBuiltinSite(host), host).toEqual({ kind: 'email', provider });
    }
    expect(resolveBuiltinSite('163.com')).toBeNull();
  });
});
