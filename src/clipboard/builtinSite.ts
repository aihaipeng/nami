import builtinSiteHostEntries from '../shared/builtinSiteHosts.json';
import type { EmailProviderId } from './emailIcons';

export type BuiltinBrandId =
  | 'github'
  | 'gitlab'
  | 'npm'
  | 'stackoverflow'
  | 'vercel'
  | 'cloudflare'
  | 'huggingface'
  | 'docker'
  | 'openai'
  | 'claude'
  | 'gemini'
  | 'perplexity'
  | 'deepseek'
  | 'linear'
  | 'notion'
  | 'figma'
  | 'google'
  | 'apple'
  | 'slack'
  | 'discord'
  | 'feishu'
  | 'atlassian'
  | 'youtube'
  | 'x'
  | 'hackernews'
  | 'reddit'
  | 'instagram'
  | 'linkedin'
  | 'telegram'
  | 'wikipedia'
  | 'medium'
  | 'spotify'
  | 'bilibili'
  | 'zhihu'
  | 'xiaohongshu'
  | 'wechat'
  | 'weibo'
  | 'douyin'
  | 'juejin'
  | 'yuque'
  | 'taobao'
  | 'jd'
  | 'lucide'
  | 'openrouter'
  | 'wallhaven'
  | 'googledrive'
  | 'googlescholar'
  | 'pinterest'
  | 'dribbble'
  | 'behance'
  | 'nytimes'
  | 'theguardian'
  | 'mdn'
  | 'arxiv'
  | 'canva'
  | 'baidu'
  | 'bing'
  | 'amazon'
  | 'netflix'
  | 'douban'
  | 'facebook'
  | 'sspai'
  | 'tradingview'
  | 'airbnb'
  | 'ctrip'
  | 'zcool'
  | 'coursera'
  | 'freecodecamp'
  | 'roadmap';

export type BuiltinSiteMatch =
  | { readonly kind: 'brand'; readonly id: BuiltinBrandId }
  | { readonly kind: 'email'; readonly provider: EmailProviderId };

type RawSiteHostEntry = {
  readonly id: string;
  readonly kind: 'brand' | 'email';
  readonly exact: readonly string[];
  readonly suffix: readonly string[];
};

const EXACT_SITE_MAP = new Map<string, BuiltinSiteMatch>();
const SUFFIX_SITE_RULES: Array<{ readonly suffix: string; readonly match: BuiltinSiteMatch }> = [];

for (const entry of builtinSiteHostEntries as readonly RawSiteHostEntry[]) {
  const match: BuiltinSiteMatch = entry.kind === 'email'
    ? Object.freeze({ kind: 'email', provider: entry.id as EmailProviderId })
    : Object.freeze({ kind: 'brand', id: entry.id as BuiltinBrandId });
  for (const host of entry.exact) {
    EXACT_SITE_MAP.set(host, match);
  }
  for (const suffix of entry.suffix) {
    SUFFIX_SITE_RULES.push({ suffix, match });
  }
}

// Longest suffix wins when multiple suffix patterns overlap.
SUFFIX_SITE_RULES.sort((a, b) => b.suffix.length - a.suffix.length);

export function resolveBuiltinSite(canonicalHost: string | null): BuiltinSiteMatch | null {
  if (!canonicalHost) return null;
  const direct = EXACT_SITE_MAP.get(canonicalHost);
  if (direct) return direct;
  const lower = canonicalHost.toLowerCase();
  if (lower !== canonicalHost) {
    const exact = EXACT_SITE_MAP.get(lower);
    if (exact) return exact;
  }
  for (let i = 0; i < SUFFIX_SITE_RULES.length; i += 1) {
    const rule = SUFFIX_SITE_RULES[i];
    if (lower.endsWith(rule.suffix)) return rule.match;
  }
  return null;
}
