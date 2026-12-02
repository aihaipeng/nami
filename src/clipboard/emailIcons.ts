import defaultIcon from '../assets/email/default.svg?url';
import gmailIcon from '../assets/email/gmail.svg?url';
import gmxIcon from '../assets/email/gmx.svg?url';
import icloudIcon from '../assets/email/icloud.svg?url';
import mailruIcon from '../assets/email/mailru.svg?url';
import neteaseIcon from '../assets/email/netease.svg?url';
import outlookIcon from '../assets/email/outlook.svg?url';
import protonIcon from '../assets/email/proton.svg?url';
import qqIcon from '../assets/email/qq.svg?url';
import yahooIcon from '../assets/email/yahoo.svg?url';
import yandexIcon from '../assets/email/yandex.svg?url';
import zohoIcon from '../assets/email/zoho.svg?url';

const EMAIL_PROVIDER_DEFINITIONS = [
  { provider: 'gmail', label: { en: 'Gmail', zh: 'Gmail' }, src: gmailIcon, badge: false, domains: ['gmail.com', 'googlemail.com'] },
  { provider: 'icloud', label: { en: 'iCloud Mail', zh: 'iCloud 邮箱' }, src: icloudIcon, badge: false, domains: ['icloud.com', 'me.com', 'mac.com'] },
  { provider: 'outlook', label: { en: 'Outlook', zh: 'Outlook' }, src: outlookIcon, badge: false, domains: ['outlook.com', 'hotmail.com', 'live.com', 'msn.com', 'outlook.cn', 'hotmail.co.uk', 'live.cn', 'live.co.uk'] },
  { provider: 'qq', label: { en: 'QQ Mail', zh: 'QQ 邮箱' }, src: qqIcon, badge: false, domains: ['qq.com', 'vip.qq.com', 'foxmail.com'] },
  { provider: 'netease', label: { en: 'NetEase Mail', zh: '网易邮箱' }, src: neteaseIcon, badge: false, domains: ['163.com', '126.com', 'yeah.net', 'vip.163.com', 'vip.126.com', '188.com'] },
  { provider: 'yahoo', label: { en: 'Yahoo Mail', zh: 'Yahoo 邮箱' }, src: yahooIcon, badge: false, domains: ['yahoo.com', 'ymail.com', 'rocketmail.com', 'yahoo.co.jp', 'yahoo.co.uk', 'yahoo.com.cn', 'yahoo.com.tw', 'yahoo.com.hk'] },
  { provider: 'proton', label: { en: 'Proton Mail', zh: 'Proton 邮箱' }, src: protonIcon, badge: false, domains: ['proton.me', 'protonmail.com', 'protonmail.ch', 'pm.me'] },
  { provider: 'mailru', label: { en: 'Mail.ru', zh: 'Mail.ru' }, src: mailruIcon, badge: false, domains: ['mail.ru', 'bk.ru', 'inbox.ru', 'list.ru', 'internet.ru'] },
  { provider: 'yandex', label: { en: 'Yandex Mail', zh: 'Yandex 邮箱' }, src: yandexIcon, badge: false, domains: ['yandex.ru', 'yandex.com', 'ya.ru', 'yandex.by', 'yandex.kz', 'yandex.ua'] },
  { provider: 'zoho', label: { en: 'Zoho Mail', zh: 'Zoho 邮箱' }, src: zohoIcon, badge: false, domains: ['zoho.com', 'zohomail.com', 'zohomail.in', 'zohomail.eu', 'zohomail.com.cn'] },
  { provider: 'gmx', label: { en: 'GMX Mail', zh: 'GMX 邮箱' }, src: gmxIcon, badge: false, domains: ['gmx.com', 'gmx.de', 'gmx.net', 'gmx.at', 'gmx.ch', 'gmx.us', 'gmx.co.uk'] },
] as const;

export type EmailProviderId = (typeof EMAIL_PROVIDER_DEFINITIONS)[number]['provider'];

export interface EmailIconSpec {
  readonly provider: EmailProviderId | null;
  readonly label: Readonly<{ en: string; zh: string }> | null;
  readonly src: string;
  readonly badge: boolean;
}

export const DEFAULT_EMAIL_ICON_SPEC: EmailIconSpec = Object.freeze({
  provider: null,
  label: null,
  src: defaultIcon,
  badge: false,
});

const iconSpecEntries = {} as Record<EmailProviderId, EmailIconSpec>;
const EMAIL_ICON_BY_DOMAIN = new Map<string, EmailIconSpec>();

for (const { provider, label, src, badge, domains } of EMAIL_PROVIDER_DEFINITIONS) {
  const spec: EmailIconSpec = Object.freeze({ provider, label: Object.freeze(label), src, badge });
  iconSpecEntries[provider] = spec;
  for (const domain of domains) {
    EMAIL_ICON_BY_DOMAIN.set(domain, spec);
  }
}

export const EMAIL_ICON_SPECS: Readonly<Record<EmailProviderId, EmailIconSpec>> = Object.freeze(iconSpecEntries);

export function resolveEmailIconSpec(domain: string | null | undefined): EmailIconSpec {
  if (!domain) return DEFAULT_EMAIL_ICON_SPEC;
  const direct = EMAIL_ICON_BY_DOMAIN.get(domain);
  if (direct) return direct;
  const lower = domain.toLowerCase();
  if (lower === domain) return DEFAULT_EMAIL_ICON_SPEC;
  return EMAIL_ICON_BY_DOMAIN.get(lower) ?? DEFAULT_EMAIL_ICON_SPEC;
}

export function resolveEmailProvider(domain: string | null | undefined): EmailProviderId | null {
  return resolveEmailIconSpec(domain).provider;
}

export function resolveEmailProviderLabel(domain: string | null | undefined, locale?: string): string | null {
  const { label } = resolveEmailIconSpec(domain);
  if (!label) return null;
  return locale === 'zh-CN' ? label.zh : label.en;
}
