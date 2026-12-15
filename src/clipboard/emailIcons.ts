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
  { provider: 'gmail', src: gmailIcon, domains: ['gmail.com', 'googlemail.com'] },
  { provider: 'icloud', src: icloudIcon, domains: ['icloud.com', 'me.com', 'mac.com'] },
  { provider: 'outlook', src: outlookIcon, domains: ['outlook.com', 'hotmail.com', 'live.com', 'msn.com', 'outlook.cn', 'hotmail.co.uk', 'live.cn', 'live.co.uk'] },
  { provider: 'qq', src: qqIcon, domains: ['qq.com', 'vip.qq.com', 'foxmail.com'] },
  { provider: 'netease', src: neteaseIcon, domains: ['163.com', '126.com', 'yeah.net', 'vip.163.com', 'vip.126.com', '188.com'] },
  { provider: 'yahoo', src: yahooIcon, domains: ['yahoo.com', 'myyahoo.com', 'ymail.com', 'rocketmail.com', 'yahoo.co.jp', 'yahoo.co.uk', 'yahoo.com.cn', 'yahoo.com.tw', 'yahoo.com.hk'] },
  { provider: 'proton', src: protonIcon, domains: ['proton.me', 'protonmail.com', 'protonmail.ch', 'pm.me'] },
  { provider: 'mailru', src: mailruIcon, domains: ['mail.ru', 'bk.ru', 'inbox.ru', 'list.ru', 'internet.ru'] },
  { provider: 'yandex', src: yandexIcon, domains: ['yandex.ru', 'yandex.com', 'ya.ru', 'yandex.by', 'yandex.kz', 'yandex.ua'] },
  { provider: 'zoho', src: zohoIcon, domains: ['zoho.com', 'zohomail.com', 'zohomail.in', 'zohomail.eu', 'zohomail.com.cn'] },
  { provider: 'gmx', src: gmxIcon, domains: ['gmx.com', 'gmx.de', 'gmx.net', 'gmx.at', 'gmx.ch', 'gmx.us', 'gmx.co.uk'] },
] as const;

export type EmailProviderId = (typeof EMAIL_PROVIDER_DEFINITIONS)[number]['provider'];

export interface EmailIconSpec {
  readonly provider: EmailProviderId | null;
  readonly src: string;
}

export const DEFAULT_EMAIL_ICON_SPEC: EmailIconSpec = Object.freeze({
  provider: null,
  src: defaultIcon,
});

const iconSpecEntries = {} as Record<EmailProviderId, EmailIconSpec>;
const EMAIL_ICON_BY_DOMAIN = new Map<string, EmailIconSpec>();

for (const { provider, src, domains } of EMAIL_PROVIDER_DEFINITIONS) {
  const spec: EmailIconSpec = Object.freeze({ provider, src });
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
