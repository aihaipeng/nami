import type { MessageKey } from './i18n';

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

export type SmartViewToggleKey = keyof SmartViewsOptions | 'linkPreview';

export type SmartDetailMatchKind =
  | 'color'
  | 'url'
  | 'json'
  | 'xml'
  | 'timestamp'
  | 'datetime'
  | 'jwt'
  | 'imageData'
  | 'number'
  | 'cron'
  | 'math'
  | 'unit'
  | 'id'
  | 'ip'
  | 'curl'
  | 'table'
  | 'markdown'
  | 'decoded';

export interface SmartViewItemDescriptor {
  id: SmartViewsItemKey | 'linkPreview';
  settingKey: `smartViews.${SmartViewsItemKey | 'linkPreview'}`;
  labelKey: MessageKey;
  subtitleKey: MessageKey;
  infoTooltipKey?: MessageKey;
  keywords: readonly string[];
}

export interface SmartViewGroupDescriptor {
  id: SmartViewsGroupKey;
  titleKey: MessageKey;
  items: readonly SmartViewItemDescriptor[];
}

export const SMART_VIEW_GROUP_ORDER: readonly SmartViewsGroupKey[] = [
  'docsUtilities',
  'urls',
  'imagesColors',
  'devDebugging',
];

export const SMART_VIEW_GROUP_ITEMS: readonly SmartViewGroupDescriptor[] = [
  {
    id: 'docsUtilities',
    titleKey: 'smartViewsGroupDocsUtilities',
    items: [
      {
        id: 'markdown',
        settingKey: 'smartViews.markdown',
        labelKey: 'smartViewsMarkdown',
        subtitleKey: 'smartViewsMarkdownSubtitle',
        keywords: ['markdown', 'md', 'preview', '排版', '预览'],
      },
      {
        id: 'table',
        settingKey: 'smartViews.table',
        labelKey: 'smartViewsTable',
        subtitleKey: 'smartViewsTableSubtitle',
        keywords: ['table', 'csv', 'tsv', '表格'],
      },
      {
        id: 'filePreview',
        settingKey: 'smartViews.filePreview',
        labelKey: 'smartViewsFilePreview',
        subtitleKey: 'smartViewsFilePreviewSubtitle',
        keywords: ['file', 'content', 'text', 'code', 'preview', 'single file', 'tab', '文件', '内容', '预览'],
      },
      {
        id: 'dateTime',
        settingKey: 'smartViews.dateTime',
        labelKey: 'smartViewsDateTime',
        subtitleKey: 'smartViewsDateTimeSubtitle',
        keywords: ['timestamp', 'datetime', 'unix', 'iso', 'time', 'date', 'microseconds', 'nanoseconds', '时间戳', '日期'],
      },
      {
        id: 'math',
        settingKey: 'smartViews.math',
        labelKey: 'smartViewsMath',
        subtitleKey: 'smartViewsMathSubtitle',
        keywords: ['math', 'arithmetic', 'expression', 'unit', 'convert', 'bytes', 'gb', 'mb', 'duration', 'temperature', 'length', 'weight', '计算', '算式', '换算', '单位', '容量', '时长'],
      },
    ],
  },
  {
    id: 'urls',
    titleKey: 'smartViewsGroupUrls',
    items: [
      {
        id: 'linkPreview',
        settingKey: 'smartViews.linkPreview',
        labelKey: 'clipboardLinkPreviews',
        subtitleKey: 'clipboardLinkPreviewsSubtitle',
        infoTooltipKey: 'smartViewsLinkPreviewInfo',
        keywords: ['link', 'preview', 'favicon', 'title', 'cover', 'network', 'request', 'web page info', '网页', '链接', '预览', '联网', '网络请求', '网页信息'],
      },
      {
        id: 'urlParams',
        settingKey: 'smartViews.urlParams',
        labelKey: 'smartViewsUrlParams',
        subtitleKey: 'smartViewsUrlParamsSubtitle',
        keywords: ['url', 'query', 'hash', 'params', '网址', '参数', '查询', '哈希'],
      },
    ],
  },
  {
    id: 'imagesColors',
    titleKey: 'smartViewsGroupImagesColors',
    items: [
      {
        id: 'imageFilePreview',
        settingKey: 'smartViews.imageFilePreview',
        labelKey: 'smartViewsImageFilePreview',
        subtitleKey: 'smartViewsImageFilePreviewSubtitle',
        keywords: ['image', 'file', 'photo', 'thumbnail', 'preview', 'png', 'jpg', 'svg', '图片', '文件', '缩略图', '预览'],
      },
      {
        id: 'inlineImage',
        settingKey: 'smartViews.inlineImage',
        labelKey: 'smartViewsInlineImage',
        subtitleKey: 'smartViewsInlineImageSubtitle',
        keywords: ['svg', 'data uri', 'base64', 'image', 'preview', '内嵌', '图片'],
      },
      {
        id: 'imageQr',
        settingKey: 'smartViews.imageQr',
        labelKey: 'smartViewsImageQr',
        subtitleKey: 'smartViewsImageQrSubtitle',
        keywords: ['qr', 'code', 'barcode', '图片', '二维码'],
      },
      {
        id: 'imagePalette',
        settingKey: 'smartViews.imagePalette',
        labelKey: 'smartViewsImagePalette',
        subtitleKey: 'smartViewsImagePaletteSubtitle',
        keywords: ['image', 'palette', 'dominant', 'color', '图片', '主色调', '色板'],
      },
      {
        id: 'color',
        settingKey: 'smartViews.color',
        labelKey: 'smartViewsColor',
        subtitleKey: 'smartViewsColorSubtitle',
        keywords: ['color', 'hex', 'rgb', 'hsl', 'swatch', '颜色', '色值'],
      },
    ],
  },
  {
    id: 'devDebugging',
    titleKey: 'smartViewsGroupDevDebugging',
    items: [
      {
        id: 'json',
        settingKey: 'smartViews.json',
        labelKey: 'smartViewsJson',
        subtitleKey: 'smartViewsJsonSubtitle',
        keywords: ['json', 'xml', 'plist', 'soap', 'format', 'minify', 'pretty', '格式化', '压缩'],
      },
      {
        id: 'curl',
        settingKey: 'smartViews.curl',
        labelKey: 'smartViewsCurl',
        subtitleKey: 'smartViewsCurlSubtitle',
        keywords: ['curl', 'http', 'request', 'header', 'body', '请求'],
      },
      {
        id: 'decoded',
        settingKey: 'smartViews.decoded',
        labelKey: 'smartViewsDecoded',
        subtitleKey: 'smartViewsDecodedSubtitle',
        keywords: ['decode', 'base64', 'url', 'percent', 'html', 'entity', 'escape', '编码', '解码'],
      },
      {
        id: 'jwt',
        settingKey: 'smartViews.jwt',
        labelKey: 'smartViewsJwt',
        subtitleKey: 'smartViewsJwtSubtitle',
        keywords: ['jwt', 'token', 'header', 'payload', 'exp', '令牌'],
      },
      {
        id: 'cron',
        settingKey: 'smartViews.cron',
        labelKey: 'smartViewsCron',
        subtitleKey: 'smartViewsCronSubtitle',
        keywords: ['cron', 'schedule', '调度', '定时'],
      },
      {
        id: 'numberBase',
        settingKey: 'smartViews.numberBase',
        labelKey: 'smartViewsNumberBase',
        subtitleKey: 'smartViewsNumberBaseSubtitle',
        keywords: ['number', 'hex', 'binary', 'octal', 'chmod', 'permission', '进制', '权限'],
      },
      {
        id: 'identifier',
        settingKey: 'smartViews.identifier',
        labelKey: 'smartViewsIdentifier',
        subtitleKey: 'smartViewsIdentifierSubtitle',
        keywords: ['uuid', 'ulid', 'objectid', 'id', '标识符'],
      },
      {
        id: 'ipCidr',
        settingKey: 'smartViews.ipCidr',
        labelKey: 'smartViewsIpCidr',
        subtitleKey: 'smartViewsIpCidrSubtitle',
        keywords: ['ip', 'ipv4', 'ipv6', 'cidr', 'subnet', 'network', '子网', '网段'],
      },
    ],
  },
];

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

export const SMART_VIEW_ITEM_GROUP: Readonly<Record<SmartViewsItemKey, SmartViewsGroupKey>> =
  Object.fromEntries(
    SMART_VIEW_GROUP_ITEMS.flatMap((group) =>
      group.items
        .filter((item): item is SmartViewItemDescriptor & { id: SmartViewsItemKey } => item.id !== 'linkPreview')
        .map((item) => [item.id, group.id]),
    ),
  ) as Readonly<Record<SmartViewsItemKey, SmartViewsGroupKey>>;

export const SMART_DETAIL_MATCH_ITEMS: Readonly<Record<SmartDetailMatchKind, SmartViewsItemKey>> = {
  color: 'color',
  url: 'urlParams',
  json: 'json',
  xml: 'json',
  timestamp: 'dateTime',
  datetime: 'dateTime',
  jwt: 'jwt',
  imageData: 'inlineImage',
  number: 'numberBase',
  cron: 'cron',
  math: 'math',
  unit: 'math',
  id: 'identifier',
  ip: 'ipCidr',
  curl: 'curl',
  table: 'table',
  markdown: 'markdown',
  decoded: 'decoded',
};

export const TEXT_ANALYSIS_SMART_ITEMS: readonly SmartViewsItemKey[] = [
  'json',
  'dateTime',
  'jwt',
  'inlineImage',
  'numberBase',
  'cron',
  'math',
  'identifier',
  'ipCidr',
  'curl',
  'decoded',
  'table',
  'markdown',
];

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

export function isResolvedSmartViewEnabled(
  resolved: SmartViewsOptions,
  item: SmartViewsItemKey,
): boolean {
  return resolved[SMART_VIEW_ITEM_GROUP[item]] && resolved[item];
}

export function isSmartViewEnabled(
  smartViews: Partial<SmartViewsOptions> | null | undefined,
  item: SmartViewsItemKey,
): boolean {
  return isResolvedSmartViewEnabled(resolveSmartViews(smartViews), item);
}

export function isEffectiveLinkPreviewEnabled(
  controls?: { linkPreviewEnabled?: boolean; smartViews?: Partial<SmartViewsOptions> } | null,
): boolean {
  return resolveSmartViews(controls?.smartViews).urls && controls?.linkPreviewEnabled !== false;
}
