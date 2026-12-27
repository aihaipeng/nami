import { describe, expect, it, vi } from 'vitest';
import { recognizeClipboardText } from './contentRecognition';
import { DEFAULT_SMART_VIEWS, isResolvedSmartViewEnabled, resolveSmartViews } from '../shared/smartViews';
import { MAX_MARKDOWN_TABLE_COLS, MAX_MARKDOWN_TABLE_ROWS } from './smartMarkdown';
import {
  analyzeDetailText,
  analyzeSmartDetail,
  buildSmartImageDataSrc,
  computeNextCronRuns,
  describeCron,
  formatCronRunTime,
  formatCronRunTimeWithSeconds,
  formatRelativeTime,
  formatSmartJson,
  formatSmartXml,
  formatUrlQueryParamsJson,
  isOpenableQrLink,
  markdownToPlainText,
  parseCurlRequest,
  parseMarkdownBlocks,
  parseSmartJwt,
  parseSmartMarkdown,
  parseSmartXml,
  parseTableData,
  parseUrlQueryParams,
} from './smartDetail';

describe('smartDetail', () => {
  it('parses and converts hex, rgb, hsl, and oklch colors including alpha', () => {
    const hex = analyzeSmartDetail('  #0ea5e9  ');
    expect(hex).toMatchObject({ kind: 'color', hex: '#0EA5E9', rgb: 'rgb(14, 165, 233)', hsl: 'hsl(199, 89%, 48%)', hasAlpha: false });

    const shortAlpha = analyzeSmartDetail('#f088');
    expect(shortAlpha).toMatchObject({ kind: 'color', hex: '#FF008888', hasAlpha: true });
    expect(shortAlpha && shortAlpha.kind === 'color' ? shortAlpha.rgb : '').toContain('rgba(255, 0, 136,');

    const rgb = analyzeSmartDetail('rgb(255, 0, 0)');
    expect(rgb).toMatchObject({ kind: 'color', hex: '#FF0000', rgb: 'rgb(255, 0, 0)', hsl: 'hsl(0, 100%, 50%)' });

    const hsl = analyzeSmartDetail('hsl(120deg 100% 50%)');
    expect(hsl).toMatchObject({ kind: 'color', hex: '#00FF00', rgb: 'rgb(0, 255, 0)' });

    const oklch = analyzeSmartDetail('oklch(0.65 0.2 250)');
    expect(oklch?.kind).toBe('color');

    expect(analyzeSmartDetail('#2026')).toBeNull();
  });

  it('parses valid JSON objects and arrays lazily and formats pretty/minified on demand', () => {
    const raw = '{"b": 2, "a": [1, true]}';
    expect(analyzeSmartDetail(raw)).toEqual({ kind: 'json' });
    expect(formatSmartJson(raw, 'pretty')).toBe('{\n  "b": 2,\n  "a": [\n    1,\n    true\n  ]\n}');
    expect(formatSmartJson(raw, 'minified')).toBe('{"b":2,"a":[1,true]}');
    expect(analyzeSmartDetail('{"broken":')).toBeNull();
    expect(analyzeSmartDetail('{}')).toBeNull();
    expect(analyzeSmartDetail('[]')).toBeNull();
    expect(analyzeSmartDetail('[1]')).toBeNull();
    expect(analyzeSmartDetail('"just a string"')).toBeNull();
    const oversized = `{"big":"${'a'.repeat(200_005)}"}`;
    expect(analyzeSmartDetail(oversized)).toBeNull();
    expect(formatSmartJson(oversized, 'pretty')).toBeNull();
    expect(formatSmartJson(oversized, 'minified')).toBeNull();
  });

  it('rejects oversized JSON formatting before stringifying while keeping JSON recognition', () => {
    const deep = `{"value":${'['.repeat(256)}0${']'.repeat(256)}}`;
    const wide = `${'['.repeat(60)}0${',0'.repeat(15_000)}${']'.repeat(60)}`;
    const stringify = vi.spyOn(JSON, 'stringify');
    const results = [formatSmartJson(deep, 'pretty'), formatSmartJson(deep, 'minified'), formatSmartJson(wide, 'pretty')];
    const stringifyCalls = stringify.mock.calls.length;
    stringify.mockRestore();

    expect(stringifyCalls).toBe(0);
    expect(results).toEqual([null, null, null]);
    expect(analyzeDetailText(deep).smart).toEqual({ kind: 'json' });
    expect(formatSmartJson(wide, 'minified') === wide).toBe(true);
    const flat = `[0${',0'.repeat(90_000)}]`;
    expect(formatSmartJson(flat, 'pretty')?.length).toBe(450_007);
  });

  it('preserves original decoded JWT sections when pretty-printing would exceed a limit', () => {
    const header = `{"alg":"HS256", "custom":${'['.repeat(256)}0${']'.repeat(256)}}`;
    const payload = `{"iat":1700000000, "values":${'['.repeat(60)}0${',0'.repeat(15_000)}${']'.repeat(60)}}`;
    const base64Url = (raw: string) => btoa(raw).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    const token = `${base64Url(header)}.${base64Url(payload)}.signature`;
    const stringify = vi.spyOn(JSON, 'stringify');
    const jwt = parseSmartJwt(token);
    const stringifyCalls = stringify.mock.calls.length;
    stringify.mockRestore();

    expect(stringifyCalls).toBe(0);
    expect(jwt?.kind).toBe('jwt');
    expect(jwt?.headerPretty === header).toBe(true);
    expect(jwt?.payloadPretty === payload).toBe(true);
    expect(jwt?.issuedAtMs).toBe(1_700_000_000_000);
  });

  it('handles long Markdown whitespace in fence detection and block rendering', () => {
    const malformedFence = '```' + ' '.repeat(32_000) + 'text and notes';
    const markdown = `intro\n${malformedFence}\n\n   ~~~~\t ts \t\ncode\n~~~~~`;
    const start = performance.now();
    const detection = parseSmartMarkdown(malformedFence);
    const blocks = parseMarkdownBlocks(markdown);
    const elapsed = performance.now() - start;

    expect(detection).toBeNull();
    expect(blocks.map(({ type }) => type)).toEqual(['paragraph', 'code']);
    expect(blocks[1]).toEqual({ type: 'code', lang: 'ts', text: 'code' });
    expect(elapsed).toBeLessThan(200);
  });

  it('handles long Markdown whitespace in headings and invalid table separators', () => {
    const headingTitle = 'text' + ' '.repeat(1_800) + 'and notes';
    const invalidSeparator = ' '.repeat(32_000) + 'text';
    const table = `| Name | Notes |\n${invalidSeparator}`;
    const start = performance.now();
    const heading = parseMarkdownBlocks(`##  ${headingTitle}  ###  `);
    const tableDetection = parseSmartMarkdown(table);
    const elapsed = performance.now() - start;

    expect(markdownToPlainText(heading)).toBe(headingTitle);
    expect(tableDetection).toBeNull();
    expect(elapsed).toBeLessThan(200);
  });

  it('recognizes Unix timestamps in seconds and milliseconds within 2015–2035 without matching ordinary numbers', () => {
    const sec = analyzeSmartDetail('1700000000');
    expect(sec?.kind).toBe('timestamp');
    if (sec?.kind === 'timestamp') {
      expect(sec.unit).toBe('seconds');
      expect(sec.iso).toBe('2023-11-14T22:13:20.000Z');
      expect(sec.local).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/);
    }

    const ms = analyzeSmartDetail('1700000000500');
    expect(ms?.kind).toBe('timestamp');
    if (ms?.kind === 'timestamp') {
      expect(ms.unit).toBe('milliseconds');
      expect(ms.iso).toBe('2023-11-14T22:13:20.500Z');
    }

    for (const nonTimestamp of [
      '2026',
      '8080',
      '123456789',
      '1262304000', // 2010-01-01 (out of 2015–2035 bounds)
      '2524608000', // 2050-01-01 (out of 2015–2035 bounds)
      '13800138000',
      '1700000000500123', // 16 digits removed
      '1700000000500123456', // 19 digits removed
      '4000123456789012', // 16-digit card number
      '9999999999',
    ]) {
      expect(analyzeSmartDetail(nonTimestamp), nonTimestamp).toBeNull();
    }
  });

  it('restricts openable QR links to safe web URLs only', () => {
    expect(isOpenableQrLink('https://example.test/path?q=1')).toBe(true);
    expect(isOpenableQrLink('www.example.test/docs')).toBe(true);
    expect(isOpenableQrLink('http://localhost:8080')).toBe(true);
    for (const unsafe of [
      'javascript:alert(1)',
      'file:///etc/passwd',
      'mailto:a@b.test',
      'ftp://ftp.example.com/pub',
      'https://user@example.test',
      'http://12345',
      'github.com/atheboron/nami',
      '4.现有解析器的高频边界补全',
      'www.1.中文',
      'README.md',
      'plain text',
    ]) {
      expect(isOpenableQrLink(unsafe), unsafe).toBe(false);
    }
  });

  it('flags qualifying query-param and hash-query URLs lazily while ignoring trivial or tracking-only single params', () => {
    expect(analyzeSmartDetail('https://example.test/video?id=42&utm_source=share&fbclid=abc&si=xyz&tab=info')).toEqual({
      kind: 'url',
    });

    expect(analyzeSmartDetail('https://example.test/post?utm_campaign=launch&spm=1.2')).toEqual({
      kind: 'url',
    });

    // Single short param (including a single short tracking param) does not open an unnecessary Params tab.
    expect(analyzeSmartDetail('https://example.test/post?utm_source=x')).toBeNull();

    // Percent-encoded single-param, multi-param, long single-param, and SPA hash-query URLs flag url (never decoded).
    expect(analyzeSmartDetail('https://example.test/wiki/%E4%B8%AD%E6%96%87?q=%E6%B5%8B%E8%AF%95')).toEqual({
      kind: 'url',
    });
    expect(analyzeSmartDetail('https://example.test/api?k0=v0&k1=v1')).toEqual({
      kind: 'url',
    });
    expect(analyzeSmartDetail('https://example.test/auth?token=0123456789abcdef')).toEqual({
      kind: 'url',
    });
    expect(analyzeSmartDetail('https://app.example.test/#/callback?code=abc123&state=xyz')).toEqual({
      kind: 'url',
    });

    // Trivial single short param, bare URL, empty query, credentialed URL, and non-HTTP URLs stay null.
    expect(analyzeSmartDetail('https://example.test/list?page=2')).toBeNull();
    expect(analyzeSmartDetail('https://app.example.test/#/section?page=2')).toBeNull();
    expect(analyzeSmartDetail('https://example.test/docs?')).toBeNull();
    expect(analyzeSmartDetail('https://example.test/docs')).toBeNull();
    expect(analyzeSmartDetail('https://user:pass@example.test/?a=1&b=2')).toBeNull();
    expect(analyzeSmartDetail('ftp://ftp.example.com/pub?x=1&utm_source=a')).toBeNull();
    expect(analyzeSmartDetail('ftp://ftp.example.com/%E4%B8%AD%E6%96%87')).toBeNull();
    expect(analyzeSmartDetail('\u200Bwww.github.com/atheboron/nami?utm_source=x&tab=code\n')).toEqual({
      kind: 'url',
    });
    expect(analyzeSmartDetail('\u200Bgithub.com/atheboron/nami?utm_source=x&tab=code\n')).toBeNull();
  });

  it('decodes URL query and SPA hash parameters on demand with single-pass decoding, duplicate keys, caps, and safe JSON export', () => {
    // 1) Standard query with UTF-8 percent encoding, '+' spaces, nested encoded URL (single-pass only), duplicates, empty value, and invalid '%'.
    const complexUrl = 'https://auth.example.test/cb?q=%E6%B5%8B%E8%AF%95+Nami&redirect_uri=https%3A%2F%2Fapp.test%2Fgo%3Fmsg%3Dhi%2520there&tag=a&tag=b&debug&bad=50%25%ZZ%E4%B8%AD';
    const parsed = parseUrlQueryParams(complexUrl);
    expect(parsed).toEqual({
      source: 'query',
      truncated: false,
      params: [
        { key: 'q', value: '测试 Nami' },
        { key: 'redirect_uri', value: 'https://app.test/go?msg=hi%20there' },
        { key: 'tag', value: 'a' },
        { key: 'tag', value: 'b' },
        { key: 'debug', value: '' },
        { key: 'bad', value: '50%%ZZ中' },
      ],
    });

    // JSON export groups repeated keys into arrays and avoids prototype pollution.
    const json = formatUrlQueryParamsJson([
      ...parsed!.params,
      { key: '__proto__', value: 'safe' },
    ]);
    expect(JSON.parse(json)).toEqual({
      q: '测试 Nami',
      redirect_uri: 'https://app.test/go?msg=hi%20there',
      tag: ['a', 'b'],
      debug: '',
      bad: '50%%ZZ中',
      ['__proto__']: 'safe',
    });

    // 2) SPA hash query fallback.
    expect(parseUrlQueryParams('https://app.example.test/#/callback?code=abc&state=hello+world')).toEqual({
      source: 'hash',
      truncated: false,
      params: [
        { key: 'code', value: 'abc' },
        { key: 'state', value: 'hello world' },
      ],
    });

    // 3) Hard cap at 64 parameters with truncated marker.
    const many = Array.from({ length: 70 }, (_, idx) => `p${idx}=${idx}`).join('&');
    const capped = parseUrlQueryParams(`https://api.example.test/search?${many}`);
    expect(capped?.source).toBe('query');
    expect(capped?.truncated).toBe(true);
    expect(capped?.params).toHaveLength(64);
    expect(capped?.params[0]).toEqual({ key: 'p0', value: '0' });
    expect(capped?.params[63]).toEqual({ key: 'p63', value: '63' });
  });

  it('parses date-time strings into timestamps and formats localized relative times', () => {
    const expectedSec = String(Date.UTC(2026, 10, 25, 0, 22, 55) / 1000);
    const expectedMs = String(Date.UTC(2026, 10, 25, 0, 22, 55));

    const isoUtc = analyzeSmartDetail('2026-11-25T00:22:55Z');
    expect(isoUtc).toMatchObject({
      kind: 'datetime',
      unixSeconds: expectedSec,
      unixMilliseconds: expectedMs,
      showLocal: true,
      showIso: false,
    });

    const isoOffset = analyzeSmartDetail('2026-11-25T08:22:55+08:00');
    expect(isoOffset).toMatchObject({
      kind: 'datetime',
      unixSeconds: expectedSec,
      iso: '2026-11-25T00:22:55.000Z',
      showIso: true,
    });

    const slashLocal = analyzeSmartDetail('2026/11/25 08:30:00');
    expect(slashLocal?.kind).toBe('datetime');

    const dateOnly = analyzeSmartDetail('2026-11-25');
    expect(dateOnly?.kind).toBe('datetime');

    const rfc = analyzeSmartDetail('Wed, 25 Nov 2026 00:22:55 GMT');
    expect(rfc).toMatchObject({
      kind: 'datetime',
      unixSeconds: expectedSec,
      iso: '2026-11-25T00:22:55.000Z',
    });

    for (const invalid of ['2026-02-30', '2026-13-01', '2026-11-25 25:00:00', '2026-11-25T00:00:00+25:00']) {
      expect(analyzeSmartDetail(invalid)).toBeNull();
    }

    const base = Date.UTC(2026, 10, 25, 0, 22, 55);
    expect(formatRelativeTime(base - 2_000, 'en', base)).toBe('just now');
    expect(formatRelativeTime(base - 2_000, 'zh-CN', base)).toBe('刚刚');
    expect(formatRelativeTime(base - 3_600_000 * 2, 'en', base)).toMatch(/2 hours ago/);
    expect(formatRelativeTime(base + 86_400_000 * 3, 'zh-CN', base)).toMatch(/3天后/);
  });

  it('decodes valid JWTs locally and rejects malformed or ordinary dotted strings', () => {
    const toBase64Url = (obj: object) => {
      const bytes = new TextEncoder().encode(JSON.stringify(obj));
      let bin = '';
      for (const byte of bytes) bin += String.fromCharCode(byte);
      return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
    };
    const token = `${toBase64Url({ alg: 'HS256', typ: 'JWT' })}.${toBase64Url({ sub: 'u_1', name: '林海', iat: 1700000000, exp: 1800000000 })}.sig_part_here`;
    const jwt = analyzeSmartDetail(token);
    expect(jwt?.kind).toBe('jwt');
    if (jwt?.kind === 'jwt') {
      expect(jwt.algorithm).toBe('HS256');
      expect(jwt.issuedAtMs).toBe(1_700_000_000_000);
      expect(jwt.expiresAtMs).toBe(1_800_000_000_000);
      expect(jwt.payloadPretty).toContain('"name": "林海"');
      expect(jwt.headerPretty).toContain('"alg": "HS256"');
    }

    expect(analyzeSmartDetail('not.a.jwt')).toBeNull();
    expect(analyzeSmartDetail(`${toBase64Url({ foo: 'bar' })}.${toBase64Url({ x: 1 })}.sig`)).toBeNull();
  });

  it('rejects removed decoded, math, and unit heuristic categories cleanly without false positives', () => {
    for (const rejected of [
      '\\u4f60\\u597d\\u4e16\\u754c',
      '"{\\"ok\\":true,\\n\\"n\\":1}"',
      'line1\\nline2\\t\\"ok\\"',
      '%E4%B8%AD%E6%96%87%20Nami',
      'hello%20world',
      'SGVsbG8gV29ybGQ=',
      'eyJ1c2VyIjoibmFtaSIsInJvbGUiOiJhZG1pbiJ9',
      '&lt;div class=&quot;card&quot;&gt;Tom &amp; Jerry&lt;/div&gt;',
      '/Users/apple/My%20Documents/report.pdf',
      '"C:\\\\Users\\\\Alice\\\\file.txt"',
      '/Users/apple/AT&amp;T.txt',
      'curl -s https://example.com/my%20file.zip',
      '(1920 * 1080) / 1024',
      '2 * 3 * 4',
      '12/25',
      '2026/12',
      '3/4',
      '2025-2026',
      '8080-8090',
      '7B',
      '8B',
      '16g',
      '5g',
      '536870912 B',
      'PT1H30M',
      'p2d',
      'P3D',
      '72 °F',
    ]) {
      expect(analyzeSmartDetail(rejected), rejected).toBeNull();
    }
  });

  it('parses UUID (v1/v4/v6/v7/Nil/Max), ULID, and MongoDB ObjectId with embedded timestamps while avoiding false positives', () => {
    // RFC 9562 official test vectors for v1, v6, v7 (all encode 2022-02-22T19:22:22.000Z)
    const uuidV1 = analyzeSmartDetail('c232ab00-9414-11ec-b3c8-9f6bdeced846');
    expect(uuidV1).toMatchObject({
      kind: 'id',
      format: 'uuid',
      typeLabel: 'UUID v1',
      epochMs: 1645557742000,
      iso: '2022-02-22T19:22:22.000Z',
      timestampUnit: 'milliseconds',
      compact: 'c232ab00941411ecb3c89f6bdeced846',
    });

    const uuidV6 = analyzeSmartDetail('1ec9414c-232a-6b00-b3c8-9f6bdeced846');
    expect(uuidV6).toMatchObject({
      kind: 'id',
      format: 'uuid',
      typeLabel: 'UUID v6',
      epochMs: 1645557742000,
      iso: '2022-02-22T19:22:22.000Z',
      timestampUnit: 'milliseconds',
    });

    const uuidV7 = analyzeSmartDetail('urn:uuid:017f22e2-79b0-7cc3-98c4-dc0c0c07398f');
    expect(uuidV7).toMatchObject({
      kind: 'id',
      format: 'uuid',
      typeLabel: 'UUID v7',
      epochMs: 1645557742000,
      iso: '2022-02-22T19:22:22.000Z',
      timestampUnit: 'milliseconds',
      compact: '017f22e279b07cc398c4dc0c0c07398f',
    });

    const uuidV4 = analyzeSmartDetail('550e8400-e29b-41d4-a716-446655440000');
    expect(uuidV4).toMatchObject({
      kind: 'id',
      format: 'uuid',
      typeLabel: 'UUID v4',
      epochMs: null,
      compact: '550e8400e29b41d4a716446655440000',
    });

    expect(analyzeSmartDetail('00000000-0000-0000-0000-000000000000')).toMatchObject({
      kind: 'id',
      format: 'uuid',
      typeLabel: 'Nil UUID',
      epochMs: null,
    });
    expect(analyzeSmartDetail('ffffffff-ffff-ffff-ffff-ffffffffffff')).toMatchObject({
      kind: 'id',
      format: 'uuid',
      typeLabel: 'Max UUID',
      epochMs: null,
    });

    const ulid = analyzeSmartDetail('01ARZ3NDEKTSV4RRFFQ69G5FAV');
    expect(ulid).toMatchObject({
      kind: 'id',
      format: 'ulid',
      typeLabel: 'ULID',
      epochMs: 1469922850259,
      iso: '2016-07-30T23:54:10.259Z',
      timestampUnit: 'milliseconds',
      uuidEquivalent: '01563e3a-b5d3-d676-4c61-efb99302bd5b',
    });

    const wrappedOid = analyzeSmartDetail('ObjectId("507f1f77bcf86cd799439011")');
    expect(wrappedOid).toMatchObject({
      kind: 'id',
      format: 'objectId',
      typeLabel: 'ObjectId',
      epochMs: 0x507f1f77 * 1000,
      iso: '2012-10-17T21:13:27.000Z',
      timestampUnit: 'seconds',
      hex: '507f1f77bcf86cd799439011',
    });

    // Reject bare 24-hex/numeric IDs, invalid RFC variant/version, 32-char MD5 hashes, and non-ULID 26-char strings.
    for (const nonId of [
      '65541a00f1a2b3c4d5e6f708', // bare ObjectId rejected
      '507123456789012345678901', // 24-digit account/order number
      '12345678-1234-9234-0234-123456789012', // invalid version 9 & variant 0
      'd41d8cd98f00b204e9800998ecf8427e', // 32-char MD5
      '000000000000000000000000', // all-zero 24-hex
      '0123456789abcdef01234567', // monotonic & 1970 timestamp
      'deadbeefcafebabe12345678', // timestamp way past 2040
      '01ARZ3NDEKTSV4RRFFQ69G5FAI', // contains forbidden 'I'
      'ABCDEFGHIJKLMNOPQRSTUVWXYZ', // 26 letters, no digits
    ]) {
      expect(analyzeSmartDetail(nonId), nonId).toBeNull();
    }
  });

  it('parses IPv4/IPv6 addresses and CIDR subnets accurately while rejecting malformed inputs', () => {
    const cidr24 = analyzeSmartDetail('192.168.1.42/24');
    expect(cidr24).toEqual({
      kind: 'ip',
      version: 4,
      ip: '192.168.1.42',
      prefix: 24,
      scope: 'private',
      network: '192.168.1.0',
      netmask: '255.255.255.0',
      broadcast: '192.168.1.255',
      hostRange: '192.168.1.1 - 192.168.1.254',
      usableHosts: '254',
      expanded: null,
      mappedIpv4: null,
      mappedIpv6: null,
      integer: null,
    });

    const bareV4 = analyzeSmartDetail('127.0.0.1');
    expect(bareV4).toEqual({
      kind: 'ip',
      version: 4,
      ip: '127.0.0.1',
      prefix: null,
      scope: 'loopback',
      network: null,
      netmask: null,
      broadcast: null,
      hostRange: null,
      usableHosts: null,
      expanded: null,
      mappedIpv4: null,
      mappedIpv6: '::ffff:127.0.0.1',
      integer: '2130706433',
    });

    const bareV6 = analyzeSmartDetail('2001:0db8:0000:0000:0000:0000:0000:0001');
    expect(bareV6).toMatchObject({
      kind: 'ip',
      version: 6,
      ip: '2001:db8::1',
      prefix: null,
      scope: 'documentation',
      expanded: '2001:0db8:0000:0000:0000:0000:0000:0001',
      mappedIpv4: null,
    });

    const mappedV6 = analyzeSmartDetail('::ffff:192.168.1.1');
    expect(mappedV6).toMatchObject({
      kind: 'ip',
      version: 6,
      ip: '::ffff:192.168.1.1',
      scope: 'private',
      mappedIpv4: '192.168.1.1',
    });

    expect(analyzeSmartDetail('::1')).toMatchObject({ kind: 'ip', version: 6, scope: 'loopback' });
    expect(analyzeSmartDetail('fe80::1')).toMatchObject({ kind: 'ip', version: 6, scope: 'linkLocal' });
    expect(analyzeSmartDetail('fd00::1')).toMatchObject({ kind: 'ip', version: 6, scope: 'uniqueLocal' });

    const v6Cidr = analyzeSmartDetail('2001:db8::/120');
    expect(v6Cidr).toMatchObject({
      kind: 'ip',
      version: 6,
      prefix: 120,
      scope: 'documentation',
      network: '2001:db8::/120',
      netmask: null,
      broadcast: null,
      hostRange: '2001:db8:: - 2001:db8::ff',
      usableHosts: '256',
    });
    expect(analyzeSmartDetail('2001:db8::/32')).toMatchObject({
      kind: 'ip',
      version: 6,
      usableHosts: '2^96',
    });

    const cidr31 = analyzeSmartDetail('10.0.0.0/31');
    expect(cidr31).toMatchObject({
      kind: 'ip',
      prefix: 31,
      scope: 'private',
      network: '10.0.0.0',
      netmask: '255.255.255.254',
      broadcast: null,
      hostRange: '10.0.0.0 - 10.0.0.1',
      usableHosts: '2',
    });

    const cidr32 = analyzeSmartDetail('8.8.8.8/32');
    expect(cidr32).toMatchObject({
      kind: 'ip',
      prefix: 32,
      scope: 'public',
      network: '8.8.8.8',
      netmask: '255.255.255.255',
      broadcast: null,
      hostRange: '8.8.8.8',
      usableHosts: '1',
    });

    const cidr0 = analyzeSmartDetail('0.0.0.0/0');
    expect(cidr0).toMatchObject({
      kind: 'ip',
      prefix: 0,
      scope: 'unspecified',
      network: '0.0.0.0',
      netmask: '0.0.0.0',
      broadcast: '255.255.255.255',
      hostRange: '0.0.0.1 - 255.255.255.254',
      usableHosts: '4,294,967,294',
    });

    expect(analyzeSmartDetail('127.0.0.0/8')).toMatchObject({ kind: 'ip', scope: 'loopback' });
    expect(analyzeSmartDetail('100.64.0.0/10')).toMatchObject({ kind: 'ip', scope: 'cgnat' });
    expect(analyzeSmartDetail('169.254.0.0/16')).toMatchObject({ kind: 'ip', scope: 'linkLocal' });
    expect(analyzeSmartDetail('224.0.0.0/4')).toMatchObject({ kind: 'ip', scope: 'multicast' });

    for (const nonCidr of [
      '256.1.1.1/24',
      '192.168.01.1/24',
      '192.168.1.0/33',
      '192.168.1.0/08',
      '192.168.1/24',
      'v1.2.3.4/24',
      '12:30',
      '09:30:00',
      'fe80::1%en0',
      '2001::db8::1',
      '2001:db8::/129',
    ]) {
      expect(analyzeSmartDetail(nonCidr), nonCidr).toBeNull();
    }
  });

  it('recognizes Markdown lazily with strict thresholds, parses GFM blocks safely, and strips syntax cleanly for plain text', () => {
    const aiReply = [
      '## Release Summary',
      '',
      'Shipped **Markdown preview** with `zero deps` and ~~old clutter~~. See [Docs](https://example.test/docs).',
      '',
      '- [x] Safe React AST',
      '- [ ] No remote image fetch',
      '',
      '> Keep clipboard fast.',
      '',
      '| Feature | Mode |',
      '| --- | :---: |',
      '| JSON | Tabs |',
      '| CIDR | Card |',
      '',
      '```ts',
      'const ok = true;',
      '```',
      '',
      '![Logo](https://tracker.test/pixel.png)',
    ].join('\n');

    expect(analyzeSmartDetail(aiReply)).toEqual({ kind: 'markdown' });

    const blocks = parseMarkdownBlocks(aiReply);
    expect(blocks.map((b) => b.type)).toEqual([
      'heading',
      'paragraph',
      'list',
      'blockquote',
      'table',
      'code',
      'paragraph',
    ]);
    expect(blocks[5]).toEqual({ type: 'code', lang: 'ts', text: 'const ok = true;' });

    const plain = markdownToPlainText(blocks);
    expect(plain).toContain('Release Summary');
    expect(plain).toContain('Shipped Markdown preview with zero deps and old clutter. See Docs.');
    expect(plain).toContain('[x] Safe React AST');
    expect(plain).toContain('[ ] No remote image fetch');
    expect(plain).toContain('Keep clipboard fast.');
    expect(plain).toContain('Feature\tMode\nJSON\tTabs\nCIDR\tCard');
    expect(plain).toContain('const ok = true;');
    expect(plain).not.toContain('**');
    expect(plain).not.toContain('```');

    // Dangerous link schemes (javascript:, data:) are downgraded to plain text, never emitted as clickable links.
    const unsafeBlocks = parseMarkdownBlocks('**Click** [bad](javascript:alert(1)) and [ok](https://example.test)');
    expect(unsafeBlocks[0]?.type).toBe('paragraph');
    if (unsafeBlocks[0]?.type === 'paragraph') {
      const links = unsafeBlocks[0].inlines.filter((node) => node.type === 'link');
      expect(links).toHaveLength(1);
      expect(links[0]?.type === 'link' ? links[0].href : null).toBe('https://example.test');
    }

    // Anchor 4: ## subheading + deterministic companion (bold / inline code / >= 2 top-level list items).
    const agentsMdDoc = [
      '# Nami',
      '',
      '核心业务在 `src-tauri/src/`，界面在 `src/`。',
      '',
      '## 产品与平台边界',
      '',
      '- **翻译隐私与无历史**：翻译结果仅驻留内存，不落库。',
      '',
      '## 研发与验收工作流',
      '',
      '1. 计划与确认',
      '2. 强制自我验收',
    ].join('\n');
    for (const doc of [
      agentsMdDoc,
      '## Summary\n\nShip **zero-allocation** matching.',
      '## API\n\nCall `parseSmartMarkdown` directly.',
      '## Checklist\n- First step\n- Second step',
      '## Steps\n1. First step\n2. Second step',
    ]) {
      expect(analyzeSmartDetail(doc), doc).toEqual({ kind: 'markdown' });
      expect(parseSmartMarkdown(doc), doc).toEqual({ kind: 'markdown' });
    }

    // Strict zero-heuristic guards: shell/python/YAML scripts, snake_case prose, single hash comments, and plain lists.
    for (const nonMarkdown of [
      '#!/usr/bin/env bash\n# build script\nexport FOO=1\necho "hi"',
      '# config comment\nimport os\ndef main():\n    return foo_bar_baz\n',
      '# Server config\nports:\n  - 8080\n  - 8443',
      '# Release Notes\n\n- **Bold** only without link or fence or table',
      '## Server config\nports:\n  - 8080\n  - 8443',
      '## Deploy\nREV=`git rev-parse --short HEAD`\necho "$REV"',
      '## Formula\nx = a ** 2 + b ** 2',
      '## Dispatch\nfoo(**kwargs, **other)',
      '## Dispatch\ndict(**a,**b)',
      '## Section Title\nJust plain prose without formatting.',
      '## ---\n- item 1\n- item 2',
      '## Note\n- only one item',
      '## Note\n- - -\n* * *',
      'foo_bar_baz and another_snake_case_name',
      'Use * to multiply 2 * 3 * 4',
      '1. single line item only',
      '# just one heading without other markdown signals',
    ]) {
      expect(analyzeSmartDetail(nonMarkdown), nonMarkdown).toBeNull();
    }

    // Hard bounds: oversized char length (> 65,536), excessive line count (> 1,500) across anchors, and linear-time guard.
    const oversizedChars = `## Oversized\n\n**Bold** ${'a'.repeat(66_000)}`;
    expect(analyzeSmartDetail(oversizedChars)).toBeNull();
    const oversizedLines = `## Many lines\n${'- **item**\n'.repeat(1_505)}`;
    expect(analyzeSmartDetail(oversizedLines)).toBeNull();
    const oversizedFenceLines = `\`\`\`ts\nconst x = 1;\n\`\`\`\n${'line\n'.repeat(1_500)}`;
    expect(analyzeSmartDetail(oversizedFenceLines)).toBeNull();
    const startLinear = performance.now();
    expect(parseSmartMarkdown(`## Heading\n${'**a '.repeat(2_000)}\n${'` '.repeat(2_000)}`)).toBeNull();
    expect(performance.now() - startLinear).toBeLessThan(50);

    // Balanced-parenthesis URLs (e.g., Wikipedia links) are preserved cleanly.
    const wikiMd = 'See [Rust](https://en.wikipedia.org/wiki/Rust_(programming_language)) for details.';
    const wikiBlocks = parseMarkdownBlocks(wikiMd);
    expect(wikiBlocks).toEqual([
      {
        type: 'paragraph',
        inlines: [
          { type: 'text', text: 'See ' },
          {
            type: 'link',
            href: 'https://en.wikipedia.org/wiki/Rust_(programming_language)',
            children: [{ type: 'text', text: 'Rust' }],
          },
          { type: 'text', text: ' for details.' },
        ],
      },
    ]);

    // GFM table caps: <= 30 columns and <= 200 body rows; parseMarkdownBlocks caps lines at 1,500.
    const wideHeaders = Array.from({ length: 35 }, (_, idx) => `H${idx}`).join(' | ');
    const wideSep = Array.from({ length: 35 }, () => '---').join(' | ');
    const wideBodyRow = Array.from({ length: 35 }, (_, idx) => `v${idx}`).join(' | ');
    const wideTableMd = [
      `| ${wideHeaders} |`,
      `| ${wideSep} |`,
      ...Array.from({ length: 210 }, () => `| ${wideBodyRow} |`),
    ].join('\n');
    const boundedTableBlocks = parseMarkdownBlocks(wideTableMd);
    expect(boundedTableBlocks).toHaveLength(1);
    const boundedTable = boundedTableBlocks[0];
    expect(boundedTable?.type).toBe('table');
    if (boundedTable?.type === 'table') {
      expect(boundedTable.header).toHaveLength(MAX_MARKDOWN_TABLE_COLS);
      expect(boundedTable.alignments).toHaveLength(MAX_MARKDOWN_TABLE_COLS);
      expect(boundedTable.rows).toHaveLength(MAX_MARKDOWN_TABLE_ROWS);
      expect(boundedTable.rows[0]).toHaveLength(MAX_MARKDOWN_TABLE_COLS);
    }

    const manyHeadingLines = Array.from({ length: 1_600 }, (_, idx) => `# Line ${idx}`).join('\n');
    expect(parseMarkdownBlocks(manyHeadingLines)).toHaveLength(1_500);
  });

  it('guards all parser paths against ReDoS and O(n^2) pathological inputs within 50ms', () => {
    const timed = (fn: () => void) => {
      const start = performance.now();
      fn();
      expect(performance.now() - start).toBeLessThan(50);
    };

    // 1) smartMarkdown CODE_LINE_RE: SELECT + 65k spaces
    timed(() => {
      expect(analyzeSmartDetail(`# Title\nSELECT${' '.repeat(64_000)}`)).toBeNull();
    });

    // 2) smartMarkdown LINK_SIGNAL_RE: 65k '['
    timed(() => {
      expect(analyzeSmartDetail('['.repeat(65_000))).toBeNull();
      expect(analyzeSmartDetail(`${'['.repeat(64_900)}](`)).toBeNull();
    });

    // 3) smartMarkdown parseInlines: unmatched backticks, **, ~~, *, and [
    timed(() => {
      expect(parseMarkdownBlocks('`'.repeat(65_000))).toHaveLength(1);
    });
    timed(() => {
      expect(parseMarkdownBlocks('``` a '.repeat(10_000))).toHaveLength(1);
    });
    timed(() => {
      const blocks = parseMarkdownBlocks('**a '.repeat(15_000));
      expect(blocks).toHaveLength(1);
      // Unmatched `**` runs must stay plain text rather than splitting into bogus `*...*` emphasis spans.
      expect(blocks[0]?.type === 'paragraph' ? blocks[0].inlines : []).toHaveLength(1);
    });
    timed(() => {
      expect(parseMarkdownBlocks('~~a '.repeat(15_000))).toHaveLength(1);
    });
    timed(() => {
      expect(parseMarkdownBlocks('*a '.repeat(20_000))).toHaveLength(1);
    });
    timed(() => {
      expect(parseMarkdownBlocks('['.repeat(65_000))).toHaveLength(1);
    });
    timed(() => {
      expect(parseMarkdownBlocks('[a]('.repeat(15_000))).toHaveLength(1);
    });
    timed(() => {
      expect(parseMarkdownBlocks('[a](()'.repeat(10_000))).toHaveLength(1);
    });

    // 4) smartTable TSV bounds & performance
    timed(() => {
      const wideCol = `a@${'b.'.repeat(5_000)}x`;
      const tsv = `col1\tcol2\tcol3\n${wideCol}\t1\t2\n${wideCol}\t3\t4`;
      const smart = analyzeSmartDetail(tsv);
      expect(smart).toEqual({ kind: 'table', format: 'tsv', rowCount: 3, colCount: 3 });
      expect(parseTableData(tsv, 'tsv')?.rows[1]?.[0]).toBe(wideCol);
    });
  });

  it('recognizes inline SVG and data:image/* URIs lazily while building canonical data URIs only on demand', () => {
    const rawSvg = '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>';
    const svg = analyzeSmartDetail(rawSvg);
    expect(svg).toEqual({
      kind: 'imageData',
      sourceKind: 'svg',
      format: 'SVG',
      extension: 'svg',
    });
    if (svg?.kind === 'imageData') {
      expect('src' in svg).toBe(false);
      expect('estimatedBytes' in svg).toBe(false);
      expect('intrinsicDimensions' in svg).toBe(false);
    }
    const svgSrc = buildSmartImageDataSrc(rawSvg)!;
    expect(svgSrc.startsWith('data:image/svg+xml;charset=utf-8,')).toBe(true);
    expect(decodeURIComponent(svgSrc)).toContain('xmlns="http://www.w3.org/2000/svg"');

    const withProlog = '<?xml version="1.0"?><!-- icon --><svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16"/></svg>';
    const svgWithXmlns = analyzeSmartDetail(withProlog);
    expect(svgWithXmlns?.kind).toBe('imageData');
    const decodedWithXmlns = decodeURIComponent(buildSmartImageDataSrc(withProlog)!);
    expect(decodedWithXmlns.match(/xmlns=/g)).toHaveLength(1);

    const pngUri = 'data:image/png;base64,iVBORw0KGgo=\n';
    const png = analyzeSmartDetail(pngUri);
    expect(png).toEqual({
      kind: 'imageData',
      sourceKind: 'data-uri',
      format: 'PNG',
      extension: 'png',
    });
    expect(buildSmartImageDataSrc(pngUri)).toBe('data:image/png;base64,iVBORw0KGgo=');

    const cleanPngUri = 'data:image/png;base64,iVBORw0KGgo=';
    const cleanPng = analyzeSmartDetail(cleanPngUri);
    expect(cleanPng?.kind).toBe('imageData');
    if (cleanPng?.kind === 'imageData') {
      expect('src' in cleanPng).toBe(false);
      expect('rawBase64' in cleanPng).toBe(false);
      expect('estimatedBytes' in cleanPng).toBe(false);
      expect('intrinsicDimensions' in cleanPng).toBe(false);
    }
    expect(buildSmartImageDataSrc(cleanPngUri)).toBe(cleanPngUri);

    const encodedSvgUri = 'data:image/svg+xml,%3Csvg%20viewBox%3D%220%200%2010%2010%22%3E%3Crect%20width%3D%2210%22%20height%3D%2210%22%2F%3E%3C%2Fsvg%3E';
    const svgUri = analyzeSmartDetail(encodedSvgUri);
    expect(svgUri).toEqual({
      kind: 'imageData',
      sourceKind: 'data-uri',
      format: 'SVG',
      extension: 'svg',
    });
    expect(decodeURIComponent(buildSmartImageDataSrc(encodedSvgUri)!)).toContain('xmlns="http://www.w3.org/2000/svg"');

    const b64Svg = btoa('<svg width="48" height="32" viewBox="0 0 48 32"><rect width="48" height="32"/></svg>');
    const b64SvgUri = analyzeSmartDetail(`data:image/svg+xml;base64,${b64Svg}`);
    expect(b64SvgUri).toEqual({
      kind: 'imageData',
      sourceKind: 'data-uri',
      format: 'SVG',
      extension: 'svg',
    });

    for (const nonImage of [
      'data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTwvc2NyaXB0Pg==',
      'data:image/png,not-base64',
      '<div class="svg">not an svg</div>',
      '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/>',
      '<svg></svg> foo <svg></svg>',
    ]) {
      expect(analyzeSmartDetail(nonImage), nonImage).toBeNull();
      expect(buildSmartImageDataSrc(nonImage), nonImage).toBeNull();
    }
  });

  it('parses strict 5-field Cron expressions, describes them bilingually, and computes future runs accurately', () => {
    const cron = analyzeSmartDetail('*/15 9-18 * * 1-5');
    expect(cron?.kind).toBe('cron');
    if (cron?.kind === 'cron') {
      expect(describeCron(cron, 'zh-CN')).toBe('工作日 09:00–18:59 每 15 分钟');
      expect(describeCron(cron, 'en')).toBe('Every 15 minutes, 09:00–18:59, Mon–Fri');

      // Wednesday 2026-11-25 08:50 local -> 09:00, 09:15, 09:30
      const wedMorning = new Date(2026, 10, 25, 8, 50, 0).getTime();
      expect(computeNextCronRuns(cron, wedMorning, 3).map(formatCronRunTime)).toEqual([
        '2026-11-25 09:00',
        '2026-11-25 09:15',
        '2026-11-25 09:30',
      ]);

      // Friday 2026-11-27 18:50 local -> skips weekend to Monday 2026-11-30 09:00
      const friEvening = new Date(2026, 10, 27, 18, 50, 0).getTime();
      expect(computeNextCronRuns(cron, friEvening, 2).map(formatCronRunTime)).toEqual([
        '2026-11-30 09:00',
        '2026-11-30 09:15',
      ]);
    }

    const daily = analyzeSmartDetail('30 8 * * *');
    expect(daily?.kind).toBe('cron');
    if (daily?.kind === 'cron') {
      expect(describeCron(daily, 'zh-CN')).toBe('每天 08:30');
      expect(describeCron(daily, 'en')).toBe('Every day at 08:30');
    }

    const leapDay = analyzeSmartDetail('0 0 29 2 *');
    expect(leapDay?.kind).toBe('cron');
    if (leapDay?.kind === 'cron') {
      const base = new Date(2026, 0, 1, 0, 0, 0).getTime();
      expect(computeNextCronRuns(leapDay, base, 1).map(formatCronRunTime)).toEqual(['2028-02-29 00:00']);
    }

    const aliased = analyzeSmartDetail('0 10 * JAN-MAR FRI-SUN');
    expect(aliased?.kind).toBe('cron');
    if (aliased?.kind === 'cron') {
      expect(aliased.dow.values).toEqual([0, 5, 6]);
      expect(describeCron(aliased, 'zh-CN')).toContain('1–3 月');
      expect(describeCron(aliased, 'en')).toContain('Jan–Mar');
    }

    const secCron = analyzeSmartDetail('*/10 * * * * *');
    expect(secCron?.kind).toBe('cron');
    if (secCron?.kind === 'cron') {
      expect(describeCron(secCron, 'zh-CN')).toBe('每 10 秒');
      expect(describeCron(secCron, 'en')).toBe('Every 10 seconds');
      const secBase = new Date(2026, 10, 25, 8, 50, 12).getTime();
      expect(computeNextCronRuns(secCron, secBase, 3).map(formatCronRunTimeWithSeconds)).toEqual([
        '2026-11-25 08:50:20',
        '2026-11-25 08:50:30',
        '2026-11-25 08:50:40',
      ]);
    }

    const quartzCron = analyzeSmartDetail('0 30 9 ? * MON-FRI');
    expect(quartzCron?.kind).toBe('cron');
    if (quartzCron?.kind === 'cron') {
      expect(describeCron(quartzCron, 'zh-CN')).toBe('工作日 09:30');
      expect(describeCron(quartzCron, 'en')).toBe('At 09:30, Mon–Fri');
    }

    const weekendCron = analyzeSmartDetail('0 9 * * 0,6');
    expect(weekendCron?.kind).toBe('cron');
    if (weekendCron?.kind === 'cron') {
      expect(describeCron(weekendCron, 'en')).toBe('At 09:00, weekends');
    }

    const singularStepCron = analyzeSmartDetail('*/1 9-17 */1 */1 *');
    expect(singularStepCron?.kind).toBe('cron');
    if (singularStepCron?.kind === 'cron') {
      expect(describeCron(singularStepCron, 'en')).toBe('Every minute, 09:00–17:59, every day, every month');
    }

    const hourlyStepZeroCron = analyzeSmartDetail('0 */1 * * *');
    expect(hourlyStepZeroCron?.kind).toBe('cron');
    if (hourlyStepZeroCron?.kind === 'cron') {
      expect(describeCron(hourlyStepZeroCron, 'en')).toBe('Every hour');
      expect(describeCron(hourlyStepZeroCron, 'zh-CN')).toBe('每小时');
    }

    const hourlyStepOffsetCron = analyzeSmartDetail('30 */1 * * *');
    expect(hourlyStepOffsetCron?.kind).toBe('cron');
    if (hourlyStepOffsetCron?.kind === 'cron') {
      expect(describeCron(hourlyStepOffsetCron, 'en')).toBe('At minute 30 of every hour');
      expect(describeCron(hourlyStepOffsetCron, 'zh-CN')).toBe('每小时第 30 分');
    }

    for (const nonCron of [
      '1 2 3 4 5',
      '1 2 3 4 5 6',
      '10 12 15 may 1', // no wildcard '*'
      '0 0 1-5 1-6 mon-fri', // no wildcard '*'
      '60 * * * *',
      '60 * * * * *',
      '0 24 * * *',
      '0 0 31 2 *',
      '*/0 * * * *',
      '0 0 * ? * ?',
      '0 0 9 * * * *',
      'hello world * * *',
    ]) {
      expect(analyzeSmartDetail(nonCron), nonCron).toBeNull();
    }
  });

  it('converts explicit radix literals (0x/0b/0o) cleanly without matching chmod or bare area codes', () => {
    expect(analyzeSmartDetail('0xFF')).toEqual({
      kind: 'number',
      dec: '255',
      hex: '0xFF',
      bin: '0b11111111',
      oct: '0o377',
      permissions: null,
    });
    expect(analyzeSmartDetail('0b1010')).toEqual({
      kind: 'number',
      dec: '10',
      hex: '0xA',
      bin: '0b1010',
      oct: '0o12',
      permissions: null,
    });
    expect(analyzeSmartDetail('0o755')).toEqual({
      kind: 'number',
      dec: '493',
      hex: '0x1ED',
      bin: '0b111101101',
      oct: '0o755',
      permissions: 'rwxr-xr-x',
    });
    expect(analyzeSmartDetail('0o4755')).toMatchObject({ kind: 'number', permissions: 'rwsr-xr-x' });
    expect(analyzeSmartDetail('0o2755')).toMatchObject({ kind: 'number', permissions: 'rwxr-sr-x' });
    expect(analyzeSmartDetail('0o1777')).toMatchObject({ kind: 'number', permissions: 'rwxrwxrwt' });
    expect(analyzeSmartDetail('0o4644')).toMatchObject({ kind: 'number', permissions: 'rwSr--r--' });
    expect(analyzeSmartDetail('0xFFFFFFFFFFFFFFFF')).toMatchObject({
      kind: 'number',
      dec: '18446744073709551615',
    });

    for (const nonNumber of ['0755', '0571', '0644', 'chmod 755', 'sudo chmod -R 0644 ./keys', '0xZZ', '0b102', '0o89', '0888', '1234']) {
      expect(analyzeSmartDetail(nonNumber), nonNumber).toBeNull();
    }
  });

  it('keeps JSON recognition unified in a single JSON.parse pass with lazy pretty/minified formatting', () => {
    const parseSpy = vi.spyOn(JSON, 'parse');
    const stringifySpy = vi.spyOn(JSON, 'stringify');
    try {
      const compact = '{"a":1,"b":[2,3]}';
      const { recognized, smart } = analyzeDetailText(compact);
      expect(recognized.match.kind).toBe('json');
      expect(smart).toEqual({ kind: 'json' });
      expect(parseSpy).toHaveBeenCalledTimes(1);
      expect(stringifySpy).toHaveBeenCalledTimes(0);

      expect(formatSmartJson(compact, 'pretty')).toBe('{\n  "a": 1,\n  "b": [\n    2,\n    3\n  ]\n}');
      expect(formatSmartJson(compact, 'minified')).toBe(compact);

      const alreadyPretty = '{\n  "a": 1\n}';
      const prettyResult = analyzeDetailText(alreadyPretty);
      expect(prettyResult.recognized.match.kind).toBe('json');
      expect(prettyResult.smart).toEqual({ kind: 'json' });
      expect(formatSmartJson(alreadyPretty, 'pretty')).toBe(alreadyPretty);
      expect(formatSmartJson(alreadyPretty, 'minified')).toBe('{"a":1}');
    } finally {
      parseSpy.mockRestore();
      stringifySpy.mockRestore();
    }

    // Strict equivalence between list recognition (untruncated) and detail auto-formatting.
    const matrix = [
      '{"name":"nami","version":2}',
      '[1, 2, 3]',
      '["alpha"]',
      '[{"id": 1}]',
      '{}',
      '[]',
      '[1]',
      '{"broken":',
      '{"a": 1, "b": undefined}',
      'const obj = { a: 1 };',
      '#610ad6',
      'https://example.test/docs?id=1&utm_source=x',
      'team@example.com',
      '1700000000',
      '*/15 9-18 * * 1-5',
      '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10"/></svg>',
    ];
    for (const input of matrix) {
      const listRec = recognizeClipboardText(input, false);
      const detail = analyzeDetailText(input);
      expect(detail.recognized.match.kind, input).toBe(listRec.match.kind);
      expect(detail.smart?.kind === 'json', input).toBe(listRec.match.kind === 'json');
      expect(detail.smart, input).toEqual(analyzeSmartDetail(input));
    }

    // Large multi-line source with backslashes must fast-reject without full-string unescape allocation.
    const largeCode = Array.from({ length: 2400 }, (_, i) => `const p${i} = "a/b"; // \\n \\t`).join('\n');
    const t0 = performance.now();
    const largeResult = analyzeDetailText(largeCode);
    const elapsedMs = performance.now() - t0;
    expect(largeResult.smart).toBeNull();
    expect(largeResult.recognized.match.kind).toBe('code');
    expect(elapsedMs).toBeLessThan(50);
  });

  it('recognizes multi-line TSV tables lazily while rejecting CSV, single-row TSV, and prose collisions', () => {
    // 1) Multi-line TSV with header + trailing empty cell & leading empty cell on body row.
    const tsvWithHeader = 'Name\tPhone\tCity\tNote\nAlice\t13800138000\tTokyo\tVIP\n\t13900139000\tOsaka\t';
    const tsvSmart = analyzeSmartDetail(tsvWithHeader);
    expect(tsvSmart).toEqual({ kind: 'table', format: 'tsv', rowCount: 3, colCount: 4 });
    const tsvParsed = parseTableData(tsvWithHeader, 'tsv');
    expect(tsvParsed).toEqual({
      format: 'tsv',
      hasHeader: true,
      rows: [
        ['Name', 'Phone', 'City', 'Note'],
        ['Alice', '13800138000', 'Tokyo', 'VIP'],
        ['', '13900139000', 'Osaka', ''],
      ],
    });
    // Preserves empty trailing tab cells when passed through analyzeDetailText (not stripped by trimClassifyNoiseBounds).
    expect(analyzeDetailText(tsvWithHeader).smart).toEqual(tsvSmart);

    // 2) Multi-line pure data TSV without header (first row starts with numeric/data values).
    const dataOnlyTsv = '1001\t2026-12-13\t99.50\n1002\t2026-12-14\t128.00';
    expect(analyzeSmartDetail(dataOnlyTsv)).toEqual({ kind: 'table', format: 'tsv', rowCount: 2, colCount: 3 });
    expect(parseTableData(dataOnlyTsv, 'tsv')?.hasHeader).toBe(false);

    // 3) Strict false-positive guards: CSV, comma prose, single-row TSV, indented code, mixed prose+TSV, unclosed quotes.
    for (const nonTable of [
      'Alice\t13800138000\talice@example.com\t91110000123456789X',
      'id,company,location\n101,Acme,SF\n102,Nami,Tokyo',
      'Hi Alice,\nThanks for your help,\nBest regards,',
      '# Release Notes, v1.0\n- Added feature A, fast\n- Fixed bug B, clean',
      'apple, banana, cherry',
      '\tconst a = 1;\n\tconst b = 2;',
      'key\tvalue',
      'a\tb\tc\n"unclosed\t2\t3',
      'Title line\nCol1\tCol2\tCol3\n1\t2\t3\nFooter paragraph.',
    ]) {
      expect(analyzeSmartDetail(nonTable)?.kind === 'table', nonTable).toBe(false);
    }

    // 4) Hard upper bounds: > 65,536 chars, > 200 rows, and > 30 cols are rejected cleanly.
    const oversizedChars = `a\tb\tc\n${'x'.repeat(22_000)}\t${'y'.repeat(22_000)}\t${'z'.repeat(22_000)}`;
    expect(analyzeSmartDetail(oversizedChars)).toBeNull();
    const oversizedRows = `id\tval\n${Array.from({ length: 205 }, (_, i) => `${i}\tok`).join('\n')}`;
    expect(analyzeSmartDetail(oversizedRows)).toBeNull();
    const wideHeader = Array.from({ length: 31 }, (_, i) => `c${i}`).join('\t');
    const wideRow = Array.from({ length: 31 }, (_, i) => `${i}`).join('\t');
    expect(analyzeSmartDetail(`${wideHeader}\n${wideRow}`)).toBeNull();
  });

  it('detects structured cURL commands lazily and parses DevTools/multiline/JSON requests on demand', () => {
    const parseSpy = vi.spyOn(JSON, 'parse');
    const stringifySpy = vi.spyOn(JSON, 'stringify');
    try {
      // 1) Chrome DevTools multiline Copy as cURL with ANSI-C $'...' body and trailing pipe.
      const devToolsCurl = [
        "curl 'https://api.example.test/v1/orders?env=prod' \\",
        "  -H 'accept: application/json' \\",
        "  -H 'authorization: Bearer tok_123' \\",
        "  -H 'content-type: application/json' \\",
        "  --data-raw $'{\"item\":\"it\\'s ok\",\"qty\":2}' \\",
        '  --compressed | jq .',
      ].join('\n');

      const detail = analyzeDetailText(devToolsCurl);
      expect(detail.recognized.match.kind).toBe('curl');
      expect(detail.smart).toEqual({ kind: 'curl' });
      // Detection phase stays completely lazy: never formats JSON eagerly.
      expect(parseSpy).not.toHaveBeenCalled();
      expect(stringifySpy).not.toHaveBeenCalled();

      const parsed = parseCurlRequest(devToolsCurl);
      expect(parsed).toEqual({
        method: 'POST',
        url: 'https://api.example.test/v1/orders?env=prod',
        headers: [
          { name: 'accept', value: 'application/json' },
          { name: 'authorization', value: 'Bearer tok_123' },
          { name: 'content-type', value: 'application/json' },
        ],
        body: '{\n  "item": "it\'s ok",\n  "qty": 2\n}',
        bodyIsJson: true,
      });
    } finally {
      parseSpy.mockRestore();
      stringifySpy.mockRestore();
    }

    // 2) Implicit methods: --json (POST + JSON headers), -I (HEAD), -G -d (GET), -XDELETE.
    const jsonFlag = parseCurlRequest(`curl --json '{"ok":true}' https://api.example.test/ping`);
    expect(jsonFlag).toMatchObject({
      method: 'POST',
      url: 'https://api.example.test/ping',
      body: '{\n  "ok": true\n}',
      bodyIsJson: true,
    });
    expect(jsonFlag?.headers).toEqual([
      { name: 'Content-Type', value: 'application/json' },
      { name: 'Accept', value: 'application/json' },
    ]);

    expect(parseCurlRequest('curl -I https://example.test/health')).toMatchObject({
      method: 'HEAD',
      url: 'https://example.test/health',
      headers: [],
      body: null,
    });

    expect(parseCurlRequest('curl -G -d "a=1" -d "b=2" https://api.example.test/search')).toMatchObject({
      method: 'GET',
      url: 'https://api.example.test/search',
      body: 'a=1&b=2',
      bodyIsJson: false,
    });

    expect(parseCurlRequest('curl -XDELETE -u admin:secret https://api.example.test/users/9')).toMatchObject({
      method: 'DELETE',
      url: 'https://api.example.test/users/9',
      headers: [{ name: 'Authorization', value: 'Basic admin:secret' }],
      body: null,
    });

    // 3) Bare trivial commands and non-cURL / oversized / unclosed quotes are cleanly rejected.
    for (const nonCurl of [
      'curl https://example.test',
      'curl --help',
      'curl -X POST not-a-url',
      "curl -H 'unclosed https://example.test",
      'echo "curl -X POST https://example.test"',
      `curl -H 'x: 1' https://example.test -d '${'a'.repeat(66_000)}'`,
    ]) {
      expect(analyzeSmartDetail(nonCurl)?.kind === 'curl', nonCurl).toBe(false);
    }
  });

  it.each([
    ['empty object', '{}', '{}'],
    ['singleton array', '[1]', '[\n  1\n]'],
    ['scalar', 'true', null],
    ['malformed object', ' {"value":} ', null],
  ])('preserves cURL body handling for a JSON %s', (_label, body, pretty) => {
    const request = parseCurlRequest(`curl --json '${body}' https://example.test`);
    expect(request).toMatchObject({ body: pretty ?? body, bodyIsJson: pretty !== null });
  });

  it.each([
    ['depth', ` {"value":${'['.repeat(256)}0${']'.repeat(256)}} `],
    ['output', ` ${'['.repeat(60)}0${',0'.repeat(15_000)}${']'.repeat(60)} `],
  ])('keeps the original cURL JSON body when formatting exceeds the %s budget', (_label, body) => {
    const curl = `curl --json '${body}' https://example.test`;
    const parse = vi.spyOn(JSON, 'parse');
    const stringify = vi.spyOn(JSON, 'stringify');
    try {
      const detail = analyzeDetailText(curl);
      expect(detail.smart).toEqual({ kind: 'curl' });
      expect(parse).not.toHaveBeenCalled();
      expect(stringify).not.toHaveBeenCalled();

      const request = parseCurlRequest(curl);
      expect(parse).toHaveBeenCalledTimes(1);
      expect(stringify.mock.calls.length).toBe(0);
      expect(request?.body === body).toBe(true);
      expect(request?.bodyIsJson).toBe(true);
    } finally {
      parse.mockRestore();
      stringify.mockRestore();
    }
  });

  it('keeps list-icon recognition and detail smart-view classification aligned across edge cases', () => {
    const encodeB64Url = (obj: object) => {
      const bytes = new TextEncoder().encode(JSON.stringify(obj));
      let bin = '';
      for (const byte of bytes) bin += String.fromCharCode(byte);
      return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
    };

    const assertAligned = (input: string, expectedListKind: string, expectedSmartKind: string | null) => {
      const listRec = recognizeClipboardText(input, false);
      const detail = analyzeDetailText(input);
      expect(listRec.match.kind, `list kind: ${input}`).toBe(expectedListKind);
      expect(detail.recognized.match.kind, `detail recognized kind: ${input}`).toBe(expectedListKind);
      expect(detail.smart?.kind ?? null, `detail smart kind: ${input}`).toBe(expectedSmartKind);
    };

    // 1) `$ curl ...` and `sudo curl ...` work identically in list, detail smart, and lazy request parser.
    for (const promptCurl of [
      '$ curl -X POST https://api.example.com/v1 -H "Accept: application/json"',
      '\u200B$ curl -X POST https://api.example.com/v1 -H "Accept: application/json"',
      'sudo curl -X POST https://api.example.com/v1 -H "Accept: application/json"',
    ]) {
      assertAligned(promptCurl, 'curl', 'curl');
      expect(parseCurlRequest(promptCurl)).toMatchObject({
        method: 'POST',
        url: 'https://api.example.com/v1',
      });
    }
    // `$\\tcurl ...` is a multi-line TSV row, NOT a shell prompt cURL.
    assertAligned('$\tcurl -X POST https://api.example.com/v1\tok\n$\techo done\tok', 'table', 'table');

    // 2) Structured types (curl / table / markdown) are never hijacked and non-curl commands stay terminal.
    assertAligned(
      'curl -X GET "https://api.example.com/search?q=hello%20world&tag=%E4%B8%AD%E6%96%87" -H "Accept: application/json"',
      'curl',
      'curl',
    );
    assertAligned('curl -s https://example.com/my%20file.zip', 'terminal', null);
    assertAligned(
      '# Pricing &amp; Plans\n- Starter &mdash; $9/mo\n- [Pro](https://example.com) &rarr; $29/mo',
      'markdown',
      'markdown',
    );
    assertAligned('Home\t%2Fdocs%2Fintro\tWelcome\nAbout\t%2Fteam\tTeam', 'table', 'table');
    assertAligned('Name\tNote\tExtra\nAlice\tA &amp; B &amp; C\t\n', 'table', 'table');

    // 3) Cron requires wildcard `*`; `2 * 3 * 4` and bare numbers stay plain.
    assertAligned('0/5 * 1 * 2', 'time', 'cron');
    assertAligned('1-2 * 3-4 * 5', 'time', 'cron');
    assertAligned('2 * 3 * 4', 'plain', null);

    // 4) TSV rows whose header starts with JS/Rust/SQL/CLI keywords must classify as table in both list and detail.
    for (const keywordTsv of [
      'type\tname\tprice\nPro\tPlan A\t29',
      'mod\towner\tstatus\nauth\tAlice\tok',
      'go\tlist\tcount\n1\t2\t3',
      'select\titem\tfrom\tqty\n1\tBook\tCN\t2',
      'sudo\tgit status\tok\nuser\tgit diff\twarn',
      '$\tgit status\t100\n$\techo hi\t0',
      'docker compose\tup\tprod\ndocker compose\tps\tprod',
    ]) {
      assertAligned(keywordTsv, 'table', 'table');
    }

    // 5) Priority non-structured prefixes (code, html, sql, filePath, SSH token, attribute CSS) are not hijacked by table/markdown.
    assertAligned('type RowA = [string, number, boolean]\ntype RowB = [string, number, boolean]', 'code', null);
    assertAligned('pub fn add(a: i32, b: i32, c: i32) -> i32\npub fn sub(a: i32, b: i32, c: i32) -> i32', 'code', null);
    assertAligned('<p>a,b,c</p>\n<p>1,2,3</p>', 'code', null);
    assertAligned('<div class="note">\n# Heading\nSee [docs](https://example.com) for **details**.\n</div>', 'code', null);
    assertAligned('SELECT `id`, `name`\nFROM users\nWHERE note = \'**vip**\'\n-- [doc](https://example.com)', 'sql', null);
    assertAligned('~/notes/**bold** `code`.md', 'filePath', null);
    assertAligned('/Users/demo/[doc](https://example.com) **v2**.md', 'filePath', null);
    assertAligned(`ssh-ed25519 ${'A'.repeat(48)}\tprod\towner`, 'token', null);
    assertAligned(`ssh-ed25519 ${'A'.repeat(48)} **prod** [ops](https://example.com)`, 'token', null);
    assertAligned('[data-x="**bold**"] { content: "`a`"; }', 'code', null);

    // 6) Multiline ObjectId is rejected by both list and detail.
    assertAligned('ObjectId(\n  "6578a1b2c3d4e5f6a7b8c9d0"\n)', 'plain', null);

    // 7) JWT alignment: rejects leading-space header and invalid payload; accepts long untruncated JWTs (>256 header / >2048 payload).
    assertAligned('IHsiYWxnIjoiSFMyNTYifQ.eyJzdWIiOiIxMjM0NTY3ODkwIn0.sig123456', 'plain', null);
    assertAligned('eyJhbGciOiJIUzI1NiJ9.not_valid_json_payload.sig123456', 'plain', null);
    const longHeaderJwt = `${encodeB64Url({ alg: 'RS256', typ: 'JWT', kid: 'k'.repeat(260) })}.${encodeB64Url({ sub: 'u_long', note: 'n'.repeat(2200) })}.sig_long`;
    assertAligned(longHeaderJwt, 'token', 'jwt');
  });

  it('gates smart views by item and category while preserving recognized list types and precedence without fallthrough', () => {
    const jwtSample = 'eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U';
    const samples: Array<{
      name: string;
      raw: string;
      item: keyof typeof DEFAULT_SMART_VIEWS;
      group: 'docsUtilities' | 'urls' | 'imagesColors' | 'devDebugging';
      expectedMatch: string;
      expectedSmartKind: string;
    }> = [
      { name: 'markdown', raw: '# Release Notes\n\n- **Fast** build — see [Docs](https://example.com)', item: 'markdown', group: 'docsUtilities', expectedMatch: 'markdown', expectedSmartKind: 'markdown' },
      { name: 'table', raw: 'Name\tRole\nAlice\tEngineer\nBob\tDesigner', item: 'table', group: 'docsUtilities', expectedMatch: 'table', expectedSmartKind: 'table' },
      { name: 'timestamp', raw: '1700000000', item: 'dateTime', group: 'docsUtilities', expectedMatch: 'time', expectedSmartKind: 'timestamp' },
      { name: 'datetime', raw: '2026-12-14', item: 'dateTime', group: 'docsUtilities', expectedMatch: 'time', expectedSmartKind: 'datetime' },
      { name: 'urlParams', raw: 'https://example.com/search?q=nami&utm_source=x', item: 'urlParams', group: 'urls', expectedMatch: 'link', expectedSmartKind: 'url' },
      { name: 'inlineImage', raw: 'data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%3E%3Ccircle%20r%3D%224%22%2F%3E%3C%2Fsvg%3E', item: 'inlineImage', group: 'imagesColors', expectedMatch: 'imageData', expectedSmartKind: 'imageData' },
      { name: 'color', raw: '#3b82f6', item: 'color', group: 'imagesColors', expectedMatch: 'color', expectedSmartKind: 'color' },
      { name: 'json', raw: '{"name":"Nami","ok":true}', item: 'json', group: 'devDebugging', expectedMatch: 'json', expectedSmartKind: 'json' },
      { name: 'xml', raw: '<plist version="1.0"><dict><key>App</key><string>Nami</string></dict></plist>', item: 'json', group: 'devDebugging', expectedMatch: 'code', expectedSmartKind: 'xml' },
      { name: 'curl', raw: 'curl -X POST https://api.example.com/v1/items -H "Accept: application/json"', item: 'curl', group: 'devDebugging', expectedMatch: 'curl', expectedSmartKind: 'curl' },
      { name: 'jwt', raw: jwtSample, item: 'jwt', group: 'devDebugging', expectedMatch: 'token', expectedSmartKind: 'jwt' },
      { name: 'cron', raw: '0 9 * * 1-5', item: 'cron', group: 'devDebugging', expectedMatch: 'time', expectedSmartKind: 'cron' },
      { name: 'numberBase', raw: '0xdeadbeef', item: 'numberBase', group: 'devDebugging', expectedMatch: 'number', expectedSmartKind: 'number' },
      { name: 'identifier', raw: '550e8400-e29b-41d4-a716-446655440000', item: 'identifier', group: 'devDebugging', expectedMatch: 'id', expectedSmartKind: 'id' },
      { name: 'ipCidr', raw: '192.168.1.0/24', item: 'ipCidr', group: 'devDebugging', expectedMatch: 'ip', expectedSmartKind: 'ip' },
    ];

    for (const sample of samples) {
      const enabledResult = analyzeDetailText(sample.raw, DEFAULT_SMART_VIEWS);
      expect(enabledResult.recognized.match.kind, `${sample.name} enabled match`).toBe(sample.expectedMatch);
      expect(enabledResult.smart?.kind, `${sample.name} enabled smart`).toBe(sample.expectedSmartKind);

      const itemDisabled = analyzeDetailText(sample.raw, { ...DEFAULT_SMART_VIEWS, [sample.item]: false });
      expect(itemDisabled.recognized, `${sample.name} recognized preserved on item off`).toEqual(enabledResult.recognized);
      expect(itemDisabled.smart, `${sample.name} smart null on item off`).toBeNull();

      const groupDisabled = analyzeDetailText(sample.raw, { ...DEFAULT_SMART_VIEWS, [sample.group]: false });
      expect(groupDisabled.recognized, `${sample.name} recognized preserved on group off`).toEqual(enabledResult.recognized);
      expect(groupDisabled.smart, `${sample.name} smart null on group off`).toBeNull();
    }

    // Disabling all text smart views preserves classification for non-smart types too.
    const allOff = Object.fromEntries(Object.keys(DEFAULT_SMART_VIEWS).map((key) => [key, false]));
    expect(analyzeDetailText('SELECT id, name FROM users;', allOff)).toEqual({
      recognized: analyzeDetailText('SELECT id, name FROM users;').recognized,
      smart: null,
    });
    expect(analyzeDetailText('2026-12-14', allOff).smart).toBeNull();
    expect(analyzeDetailText('1700000000', allOff).smart).toBeNull();
  });

  it('skips JWT pretty-printing when disabled and enforces resolved smart-view and markdown line bounds', () => {
    const encodeB64Url = (obj: object) => btoa(JSON.stringify(obj)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    const jwtSample = `${encodeB64Url({ alg: 'HS256', typ: 'JWT' })}.${encodeB64Url({ sub: '123', iat: 1_700_000_000, exp: 1_800_000_000 })}.sig_test_123`;

    const full = parseSmartJwt(jwtSample);
    expect(full?.headerPretty).toContain('"alg": "HS256"');
    expect(full?.payloadPretty).toContain('"sub": "123"');

    const slim = parseSmartJwt(jwtSample, { includePretty: false });
    expect(slim).toMatchObject({
      kind: 'jwt',
      algorithm: 'HS256',
      headerPretty: '',
      payloadPretty: '',
      issuedAtMs: 1_700_000_000_000,
      expiresAtMs: 1_800_000_000_000,
    });

    const disabledJwt = analyzeDetailText(jwtSample, { ...DEFAULT_SMART_VIEWS, jwt: false });
    expect(disabledJwt.recognized.match).toEqual({ kind: 'token' });
    expect(disabledJwt.smart).toBeNull();

    const resolved = resolveSmartViews({ ...DEFAULT_SMART_VIEWS, devDebugging: false, markdown: false });
    expect(isResolvedSmartViewEnabled(resolved, 'json')).toBe(false);
    expect(isResolvedSmartViewEnabled(resolved, 'markdown')).toBe(false);
    expect(isResolvedSmartViewEnabled(resolved, 'table')).toBe(true);

    expect(parseSmartMarkdown('```ts\nconst x = 1;\n   ```   ')).toEqual({ kind: 'markdown' });
    expect(parseSmartMarkdown('```ts\nconst x = 1;\n``')).toBeNull();
    expect(parseSmartMarkdown(`# Title\n${'- item\n'.repeat(1_505)}`)).toBeNull();
    expect(parseSmartMarkdown(`\`\`\`ts\nconst x = 1;\n\`\`\`\n${'line\n'.repeat(1_500)}`)).toBeNull();
  });

  it('parses and formats well-formed XML lazily while excluding SVG, HTML, and malformed markup', () => {
    const rawXml = '<config><server host="localhost">8080</server><feature enabled="true"/><note>a &amp; b</note></config>';
    expect(analyzeSmartDetail(rawXml)).toEqual({ kind: 'xml' });
    const prettyXml = formatSmartXml(rawXml, 'pretty');
    expect(prettyXml).toBe([
      '<config>',
      '  <server host="localhost">8080</server>',
      '  <feature enabled="true"/>',
      '  <note>a &amp; b</note>',
      '</config>',
    ].join('\n'));
    expect(formatSmartXml(prettyXml!, 'minified')).toBe(rawXml);

    const xmlWithDecl = '<?xml version="1.0" encoding="UTF-8"?><greeting><![CDATA[<hi>]]></greeting>';
    expect(parseSmartXml(xmlWithDecl)).toEqual({ kind: 'xml' });
    expect(formatSmartXml(xmlWithDecl, 'pretty')).toBe([
      '<?xml version="1.0" encoding="UTF-8"?>',
      '<greeting>',
      '  <![CDATA[<hi>]]>',
      '</greeting>',
    ].join('\n'));

    // SVG continues to resolve to inlineImage rather than XML.
    expect(analyzeSmartDetail('<svg xmlns="http://www.w3.org/2000/svg"><circle r="4"/></svg>')?.kind).toBe('imageData');

    // HTML, single flat tags, mismatched tags, and unquoted attributes must stay rejected.
    for (const nonXml of [
      '<!DOCTYPE html><html><body><p>Hi</p></body></html>',
      '<html><body><p>Hi</p></body></html>',
      '<div class="box"><br><span>Hi</span></div>',
      '<div class=unquoted><span>Hi</span></div>',
      '<greeting>hello</greeting>',
      '<open><child></wrong></open>',
      '<root><a/></root><extra><b/></extra>',
    ]) {
      expect(parseSmartXml(nonXml), nonXml).toBeNull();
    }
  });

  it('keeps L1 and L2 aligned across retained deterministic smart views including XML prologs/doctypes', () => {
    const check = (text: string, expectedMatch: string, expectedSmartKind: string) => {
      expect(recognizeClipboardText(text).match.kind, `L1:${text}`).toBe(expectedMatch);
      expect(analyzeDetailText(text).smart?.kind, `L2:${text}`).toBe(expectedSmartKind);
    };
    check('1700000000', 'time', 'timestamp');
    check('1700000000500', 'time', 'timestamp');
    check('*/10 * * * * *', 'time', 'cron');
    check('2001:db8::/32', 'ip', 'ip');
    check('::1', 'ip', 'ip');
    check('fe80::1', 'ip', 'ip');
    check('0o755', 'number', 'number');
    check('ObjectId("507f1f77bcf86cd799439011")', 'id', 'id');
    check('<root><item>ok</item></root>', 'code', 'xml');
    check('<!-- header --><root><item>1</item></root>', 'code', 'xml');
    check('<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist><dict/></plist>', 'code', 'xml');
    check('sudo curl -X POST https://api.example.com -d \'{"ok":true}\'', 'curl', 'curl');
  });

  it('rejects unclosed repeated markdown link prefixes in linear time without stalling', () => {
    const payload = '![a](http://a'.repeat(5_040);
    expect(payload.length).toBeLessThanOrEqual(65_536);
    const start = performance.now();
    expect(parseSmartMarkdown(payload)).toBeNull();
    expect(performance.now() - start).toBeLessThan(100);
    expect(parseSmartMarkdown('[Docs](https://example.test/docs)')).not.toBeNull();
  });

  it('validates base64 SVGs through XML guard and rejects script, foreignObject, and >64 use elements', () => {
    const toDataUri = (svg: string) => `data:image/svg+xml;base64,${btoa(svg)}`;
    const valid = toDataUri('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>');
    const withScript = toDataUri('<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>');
    const withForeign = toDataUri('<svg xmlns="http://www.w3.org/2000/svg"><foreignObject/></svg>');
    const useBomb = toDataUri(`<svg xmlns="http://www.w3.org/2000/svg"><defs><rect id="r"/></defs>${'<use href="#r"/>'.repeat(65)}</svg>`);
    expect(buildSmartImageDataSrc(valid)).toBe(valid);
    expect(buildSmartImageDataSrc(withScript)).toBeNull();
    expect(buildSmartImageDataSrc(withForeign)).toBeNull();
    expect(buildSmartImageDataSrc(useBomb)).toBeNull();
  });
});
