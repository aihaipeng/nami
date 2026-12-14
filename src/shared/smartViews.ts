export type SmartViewsGroupKey =
  | 'docsUtilities'
  | 'urls'
  | 'imagesColors'
  | 'devDebugging';

export type SmartViewsItemKey =
  | 'markdown'
  | 'table'
  | 'filePreview'
  | 'dateTime'
  | 'math'
  | 'urlParams'
  | 'imageFilePreview'
  | 'inlineImage'
  | 'imageQr'
  | 'imagePalette'
  | 'color'
  | 'json'
  | 'curl'
  | 'decoded'
  | 'jwt'
  | 'cron'
  | 'numberBase'
  | 'identifier'
  | 'ipCidr';

export type SmartViewsOptions = Record<SmartViewsGroupKey | SmartViewsItemKey, boolean>;

export type SmartViewsPatch = Partial<SmartViewsOptions>;

export const DEFAULT_SMART_VIEWS: Readonly<SmartViewsOptions> = {
  docsUtilities: true,
  urls: true,
  imagesColors: true,
  devDebugging: true,
  markdown: true,
  table: true,
  filePreview: true,
  dateTime: true,
  math: true,
  urlParams: true,
  imageFilePreview: true,
  inlineImage: true,
  imageQr: true,
  imagePalette: true,
  color: true,
  json: true,
  curl: true,
  decoded: true,
  jwt: true,
  cron: true,
  numberBase: true,
  identifier: true,
  ipCidr: true,
};

export const SMART_VIEW_ITEM_GROUP: Readonly<Record<SmartViewsItemKey, SmartViewsGroupKey>> = {
  markdown: 'docsUtilities',
  table: 'docsUtilities',
  filePreview: 'docsUtilities',
  dateTime: 'docsUtilities',
  math: 'docsUtilities',
  urlParams: 'urls',
  imageFilePreview: 'imagesColors',
  inlineImage: 'imagesColors',
  imageQr: 'imagesColors',
  imagePalette: 'imagesColors',
  color: 'imagesColors',
  json: 'devDebugging',
  curl: 'devDebugging',
  decoded: 'devDebugging',
  jwt: 'devDebugging',
  cron: 'devDebugging',
  numberBase: 'devDebugging',
  identifier: 'devDebugging',
  ipCidr: 'devDebugging',
};

const SMART_VIEW_KEYS = Object.keys(DEFAULT_SMART_VIEWS) as (keyof SmartViewsOptions)[];

export function resolveSmartViews(value?: Partial<SmartViewsOptions> | null): SmartViewsOptions {
  if (!value) return { ...DEFAULT_SMART_VIEWS };
  const resolved = { ...DEFAULT_SMART_VIEWS };
  for (const key of SMART_VIEW_KEYS) {
    if (typeof value[key] === 'boolean') {
      resolved[key] = value[key];
    }
  }
  return resolved;
}

export function isSmartViewEnabled(
  smartViews: Partial<SmartViewsOptions> | null | undefined,
  item: SmartViewsItemKey,
): boolean {
  const resolved = resolveSmartViews(smartViews);
  return resolved[SMART_VIEW_ITEM_GROUP[item]] && resolved[item];
}

export function isEffectiveLinkPreviewEnabled(
  controls?: { linkPreviewEnabled?: boolean; smartViews?: Partial<SmartViewsOptions> } | null,
): boolean {
  return resolveSmartViews(controls?.smartViews).urls && controls?.linkPreviewEnabled !== false;
}
