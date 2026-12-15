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
  parseSmartUnit,
  parseSmartXml,
  parseTableData,
  parseUrlQueryParams,
  resolveSmartDecoded,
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

  it('recognizes Unix timestamps in seconds and milliseconds without matching ordinary numbers', () => {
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

    const us = analyzeSmartDetail('1700000000500123');
    expect(us?.kind).toBe('timestamp');
    if (us?.kind === 'timestamp') {
      expect(us.unit).toBe('microseconds');
      expect(us.iso).toBe('2023-11-14T22:13:20.500Z');
    }

    const ns = analyzeSmartDetail('1700000000500123456');
    expect(ns?.kind).toBe('timestamp');
    if (ns?.kind === 'timestamp') {
      expect(ns.unit).toBe('nanoseconds');
      expect(ns.iso).toBe('2023-11-14T22:13:20.500Z');
    }

    for (const nonTimestamp of ['2026', '8080', '123456789', '9999999999', '13800138000', '9999999999999999', '9999999999999999999']) {
      expect(analyzeSmartDetail(nonTimestamp)).toBeNull();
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
      'github.com/aihaipeng/nami',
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
    expect(analyzeSmartDetail('\u200Bwww.github.com/aihaipeng/nami?utm_source=x&tab=code\n')).toEqual({
      kind: 'url',
    });
    expect(analyzeSmartDetail('\u200Bgithub.com/aihaipeng/nami?utm_source=x&tab=code\n')).toBeNull();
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

  it('decodes escaped strings, percent-encoded fragments, and Base64 text lazily without false positives', () => {
    const stringifySpy = vi.spyOn(JSON, 'stringify');
    try {
      const unicode = analyzeSmartDetail('\\u4f60\\u597d\\u4e16\\u754c');
      expect(unicode).toEqual({ kind: 'decoded', encoding: 'escape' });
      expect(stringifySpy).not.toHaveBeenCalled();
      expect(resolveSmartDecoded('\\u4f60\\u597d\\u4e16\\u754c', 'escape')).toEqual({
        encoding: 'escape',
        text: '你好世界',
        jsonPretty: null,
      });

      const quotedJsonRaw = '"{\\"ok\\":true,\\n\\"n\\":1}"';
      const quotedJson = analyzeSmartDetail(quotedJsonRaw);
      expect(quotedJson).toEqual({ kind: 'decoded', encoding: 'escape' });
      const resolvedQuotedJson = resolveSmartDecoded(quotedJsonRaw, 'escape');
      expect(resolvedQuotedJson).toEqual({
        encoding: 'escape',
        text: '{"ok":true,\n"n":1}',
        jsonPretty: '{\n  "ok": true,\n  "n": 1\n}',
      });

      const logEscapeRaw = 'line1\\nline2\\t\\"ok\\"';
      expect(analyzeSmartDetail(logEscapeRaw)).toEqual({ kind: 'decoded', encoding: 'escape' });
      expect(resolveSmartDecoded(logEscapeRaw, 'escape')).toEqual({
        encoding: 'escape',
        text: 'line1\nline2\t"ok"',
        jsonPretty: null,
      });

      for (const nonEscape of ['C:\\Users\\new\\test', '\\\\server\\share\\file', '/^\\d+\\s+\\w+$/', 'foo\\\\bar\\\\baz']) {
        expect(analyzeSmartDetail(nonEscape)).toBeNull();
      }

      const pctRaw = '%E4%B8%AD%E6%96%87%20Nami';
      expect(analyzeSmartDetail(pctRaw)).toEqual({ kind: 'decoded', encoding: 'url' });
      expect(resolveSmartDecoded(pctRaw, 'url')).toEqual({
        encoding: 'url',
        text: '中文 Nami',
        jsonPretty: null,
      });
      expect(analyzeSmartDetail('50% off, 20% discount')).toBeNull();

      const b64Raw = 'SGVsbG8gV29ybGQ=';
      expect(analyzeSmartDetail(b64Raw)).toEqual({ kind: 'decoded', encoding: 'base64' });
      expect(resolveSmartDecoded(b64Raw, 'base64')).toEqual({
        encoding: 'base64',
        text: 'Hello World',
        jsonPretty: null,
      });

      stringifySpy.mockClear();
      const b64JsonRaw = 'eyJ1c2VyIjoibmFtaSIsInJvbGUiOiJhZG1pbiJ9';
      expect(analyzeSmartDetail(b64JsonRaw)).toEqual({ kind: 'decoded', encoding: 'base64' });
      expect(stringifySpy).not.toHaveBeenCalled();
      expect(resolveSmartDecoded(b64JsonRaw, 'base64')).toEqual({
        encoding: 'base64',
        text: '{"user":"nami","role":"admin"}',
        jsonPretty: '{\n  "user": "nami",\n  "role": "admin"\n}',
      });

      // Preserves leading/trailing zero-width noise trimming identically across Phase 1 and Phase 2.
      const noisyUnicode = '\u200B\\u4f60\\u597d\uFEFF';
      expect(analyzeDetailText(noisyUnicode).smart).toEqual({ kind: 'decoded', encoding: 'escape' });
      expect(resolveSmartDecoded(noisyUnicode, 'escape')).toEqual({
        encoding: 'escape',
        text: '你好',
        jsonPretty: null,
      });
    } finally {
      stringifySpy.mockRestore();
    }

    for (const nonB64 of [
      'ClipboardSmartDetail',
      'a1b2c3d4e5f60718293a4b5c6d7e8f90',
      'my-feature-branch-name',
      'hello_world_test_case',
      '/////wAAAQID',
    ]) {
      expect(analyzeSmartDetail(nonB64)).toBeNull();
    }
  });

  it('decodes HTML entities (named, decimal, hex, and embedded JSON) while avoiding noisy normal HTML false positives', () => {
    const escapedMarkupRaw = '&lt;div class=&quot;card&quot;&gt;Tom &amp; Jerry&lt;/div&gt;';
    expect(analyzeSmartDetail(escapedMarkupRaw)).toEqual({ kind: 'decoded', encoding: 'html' });
    expect(resolveSmartDecoded(escapedMarkupRaw, 'html')).toEqual({
      encoding: 'html',
      text: '<div class="card">Tom & Jerry</div>',
      jsonPretty: null,
    });

    const numericChineseRaw = '&#x4E2D;&#25991; &#x1F600; can&#39;t';
    expect(analyzeSmartDetail(numericChineseRaw)).toEqual({ kind: 'decoded', encoding: 'html' });
    expect(resolveSmartDecoded(numericChineseRaw, 'html')).toEqual({
      encoding: 'html',
      text: "中文 😀 can't",
      jsonPretty: null,
    });

    const escapedJsonRaw = '{&quot;id&quot;:1,&quot;ok&quot;:true,&quot;msg&quot;:&quot;A &amp; B&quot;}';
    expect(analyzeSmartDetail(escapedJsonRaw)).toEqual({ kind: 'decoded', encoding: 'html' });
    expect(resolveSmartDecoded(escapedJsonRaw, 'html')).toEqual({
      encoding: 'html',
      text: '{"id":1,"ok":true,"msg":"A & B"}',
      jsonPretty: '{\n  "id": 1,\n  "ok": true,\n  "msg": "A & B"\n}',
    });

    const plainTypographyRaw = 'Tom &amp; Jerry &mdash; &copy; 2026 &euro;10';
    expect(analyzeSmartDetail(plainTypographyRaw)).toEqual({ kind: 'decoded', encoding: 'html' });
    expect(resolveSmartDecoded(plainTypographyRaw, 'html')).toEqual({
      encoding: 'html',
      text: 'Tom & Jerry — © 2026 €10',
      jsonPretty: null,
    });

    const htmlWithNumericCjkRaw = '<p>&#x4E2D;&#x6587;</p>';
    expect(analyzeSmartDetail(htmlWithNumericCjkRaw)).toEqual({ kind: 'decoded', encoding: 'html' });
    expect(resolveSmartDecoded(htmlWithNumericCjkRaw, 'html')).toEqual({
      encoding: 'html',
      text: '<p>中文</p>',
      jsonPretty: null,
    });

    const htmlWithEscapedCodeBlockRaw = '<pre>&lt;script&gt;alert(1)&lt;/script&gt;</pre>';
    expect(analyzeSmartDetail(htmlWithEscapedCodeBlockRaw)).toEqual({ kind: 'decoded', encoding: 'html' });
    expect(resolveSmartDecoded(htmlWithEscapedCodeBlockRaw, 'html')).toEqual({
      encoding: 'html',
      text: '<pre><script>alert(1)</script></pre>',
      jsonPretty: null,
    });

    // Reject noisy normal HTML markup with routine &amp;/&nbsp;/&copy;, prototype keys, and invalid code points.
    for (const nonHtmlEntity of [
      '<a href="https://example.test?a=1&amp;b=2">Open</a>',
      '<div class="footer">&copy; 2026 Nami &nbsp; All rights reserved</div>',
      '<!DOCTYPE html><html><body><p>A &amp; B</p></body></html>',
      '<p>He said &quot;hello&quot; &amp; left</p>',
      'if (a && b) { return c; }',
      'foo &unknownEntity; bar',
      '&constructor; &toString; &__proto__;',
      '&#0; &#xD800; &#99999999;',
      'line 1\nline 2 &amp; still plain prose\nline 3',
    ]) {
      expect(analyzeSmartDetail(nonHtmlEntity)).toBeNull();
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

    const rawOid = analyzeSmartDetail('65541a00f1a2b3c4d5e6f708');
    expect(rawOid).toMatchObject({
      kind: 'id',
      format: 'objectId',
      typeLabel: 'ObjectId',
      epochMs: 0x65541a00 * 1000,
      timestampUnit: 'seconds',
      hex: null,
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

    // Reject invalid RFC variant/version, 32-char MD5 hashes, out-of-range bare 24-hex, and non-ULID 26-char strings.
    for (const nonId of [
      '12345678-1234-9234-0234-123456789012', // invalid version 9 & variant 0
      'd41d8cd98f00b204e9800998ecf8427e', // 32-char MD5
      '000000000000000000000000', // all-zero 24-hex
      '0123456789abcdef01234567', // monotonic & 1970 timestamp
      'deadbeefcafebabe12345678', // timestamp way past 2040
      '01ARZ3NDEKTSV4RRFFQ69G5FAI', // contains forbidden 'I'
      'ABCDEFGHIJKLMNOPQRSTUVWXYZ', // 26 letters, no digits
    ]) {
      expect(analyzeSmartDetail(nonId)).toBeNull();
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

    // Strict false-positive guards: shell/python scripts, snake_case prose, single hash comments, and plain lists.
    for (const nonMarkdown of [
      '#!/usr/bin/env bash\n# build script\nexport FOO=1\necho "hi"',
      '# config comment\nimport os\ndef main():\n    return foo_bar_baz\n',
      'foo_bar_baz and another_snake_case_name',
      'Use * to multiply 2 * 3 * 4',
      '1. single line item only',
      '# just one heading without other markdown signals',
    ]) {
      expect(analyzeSmartDetail(nonMarkdown)).toBeNull();
    }

    // Hard bounds: oversized char length (> 65,536) and excessive line count (> 1,500) are rejected cleanly.
    const oversizedChars = `## Oversized\n\n**Bold** ${'a'.repeat(66_000)}`;
    expect(analyzeSmartDetail(oversizedChars)).toBeNull();
    const oversizedLines = `## Many lines\n${'- **item**\n'.repeat(1_505)}`;
    expect(analyzeSmartDetail(oversizedLines)).toBeNull();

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
      expect(parseMarkdownBlocks('**a '.repeat(15_000))).toHaveLength(1);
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

    // 4) smartTable DATA_VALUE_CELL_RE: 10 KB pathological CSV cell
    timed(() => {
      const evilEmailCell = `a@${'b.'.repeat(5_000)}x`;
      const csv = `col1,col2,col3\n${evilEmailCell},1,2\n${evilEmailCell},3,4`;
      const smart = analyzeSmartDetail(csv);
      expect(smart).toEqual({ kind: 'table', format: 'csv', rowCount: 3, colCount: 3 });
      expect(parseTableData(csv, 'csv')?.rows[1]?.[0]).toBe(evilEmailCell);
    });

    // 5) smartDetail hasEmbeddedSingleQuoted: "'" + "\\n".repeat(40_000) + "'x"
    timed(() => {
      expect(analyzeSmartDetail(`'${'\\n'.repeat(40_000)}'x`)).toEqual({ kind: 'decoded', encoding: 'escape' });
      expect(analyzeSmartDetail(`s = '${'\\n'.repeat(40_000)}' `)).toBeNull();
    });

    // 6) smartDetail unescapeTextSequences: "\\u{".repeat(40_000)
    timed(() => {
      expect(analyzeSmartDetail('\\u{'.repeat(40_000))).toBeNull();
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
    ]) {
      expect(analyzeSmartDetail(nonImage)).toBeNull();
      expect(buildSmartImageDataSrc(nonImage)).toBeNull();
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

    for (const nonCron of [
      '1 2 3 4 5',
      '1 2 3 4 5 6',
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

  it('evaluates safe arithmetic expressions without eval and avoids dates, IDs, and overflows', () => {
    expect(analyzeSmartDetail('(1920 * 1080) / 1024')).toEqual({
      kind: 'math',
      result: '2025',
      formatted: '2,025',
    });
    expect(analyzeSmartDetail('3980 * 0.85')).toEqual({
      kind: 'math',
      result: '3383',
      formatted: '3,383',
    });
    expect(analyzeSmartDetail('0.1 + 0.2')).toEqual({
      kind: 'math',
      result: '0.3',
      formatted: null,
    });
    expect(analyzeSmartDetail('-(3 + 4) * 2 + 100 % 7')).toEqual({
      kind: 'math',
      result: '-12',
      formatted: null,
    });
    expect(analyzeSmartDetail('2 ** 10')).toEqual({
      kind: 'math',
      result: '1024',
      formatted: '1,024',
    });
    expect(analyzeSmartDetail('1920 × 1080')).toEqual({
      kind: 'math',
      result: '2073600',
      formatted: '2,073,600',
    });
    // Multiplication with 3 operands must be recognized as math, not 5-field Cron.
    expect(analyzeSmartDetail('2 * 3 * 4')).toEqual({
      kind: 'math',
      result: '24',
      formatted: null,
    });

    for (const nonMath of [
      '42',
      '(123)',
      '10 / 0',
      '10 % 0',
      '2026-11',
      '11-25',
      '400-800-1234',
      '01-02',
      '2026/11/25',
      '11/25/2026',
      '9 ** 9 ** 9',
      'alert(1) + 2',
      `${'('.repeat(40)}1+1${')'.repeat(40)}`,
    ]) {
      expect(analyzeSmartDetail(nonMath)).toBeNull();
    }
  });

  it('converts radix literals and Unix octal permissions cleanly', () => {
    expect(analyzeSmartDetail('0xFF')).toEqual({
      kind: 'number',
      dec: '255',
      hex: '0xFF',
      bin: '0b11111111',
      oct: '0o377',
      permissions: null,
      preferPermissionsFirst: false,
    });
    expect(analyzeSmartDetail('0b1010')).toEqual({
      kind: 'number',
      dec: '10',
      hex: '0xA',
      bin: '0b1010',
      oct: '0o12',
      permissions: null,
      preferPermissionsFirst: false,
    });
    expect(analyzeSmartDetail('0o755')).toEqual({
      kind: 'number',
      dec: '493',
      hex: '0x1ED',
      bin: '0b111101101',
      oct: '0o755',
      permissions: 'rwxr-xr-x',
      preferPermissionsFirst: false,
    });
    expect(analyzeSmartDetail('0755')).toEqual({
      kind: 'number',
      dec: '493',
      hex: '0x1ED',
      bin: '0b111101101',
      oct: '0o755',
      permissions: 'rwxr-xr-x',
      preferPermissionsFirst: true,
    });
    expect(analyzeSmartDetail('chmod 755')).toMatchObject({
      kind: 'number',
      oct: '0o755',
      permissions: 'rwxr-xr-x',
      preferPermissionsFirst: true,
    });
    expect(analyzeSmartDetail('sudo chmod -R 0644 ./keys')).toMatchObject({
      kind: 'number',
      oct: '0o644',
      permissions: 'rw-r--r--',
      preferPermissionsFirst: true,
    });
    expect(analyzeSmartDetail('0o4755')).toMatchObject({ kind: 'number', permissions: 'rwsr-xr-x' });
    expect(analyzeSmartDetail('0o2755')).toMatchObject({ kind: 'number', permissions: 'rwxr-sr-x' });
    expect(analyzeSmartDetail('0o1777')).toMatchObject({ kind: 'number', permissions: 'rwxrwxrwt' });
    expect(analyzeSmartDetail('0o4644')).toMatchObject({ kind: 'number', permissions: 'rwSr--r--' });
    expect(analyzeSmartDetail('0xFFFFFFFFFFFFFFFF')).toMatchObject({
      kind: 'number',
      dec: '18446744073709551615',
    });

    for (const nonNumber of ['0xZZ', '0b102', '0o89', '0888', 'chmod 999', 'chmod +x script.sh', '1234']) {
      expect(analyzeSmartDetail(nonNumber)).toBeNull();
    }
  });

  it('decodes genuine escaped payloads while rejecting shell commands, code snippets, prose, paths, and LaTeX', () => {
    const positiveCases: Array<{ label: string; input: string; expectedText: string; expectJson?: boolean }> = [
      { label: 'pure unicode', input: '\\u4f60\\u597d\\u4e16\\u754c', expectedText: '你好世界' },
      { label: 'single unicode', input: '\\u4f60', expectedText: '你' },
      { label: 'es6 codepoint', input: '\\u{1F600}\\u{1F680}', expectedText: '😀🚀' },
      { label: 'mixed ascii + unicode', input: 'Hello \\u4e16\\u754c!', expectedText: 'Hello 世界!' },
      { label: 'multiline java properties unicode', input: 'app.title=\\u6d6a\\u6f6e\napp.subtitle=\\u526a\\u8d34\\u677f', expectedText: 'app.title=浪潮\napp.subtitle=剪贴板' },
      { label: 'quoted JSON string containing JSON', input: '"{\\"ok\\":true,\\n\\"n\\":1}"', expectedText: '{"ok":true,\n"n":1}', expectJson: true },
      { label: 'quoted JSON string with quotes and newline', input: '"He said \\"hello\\"\\nLine 2"', expectedText: 'He said "hello"\nLine 2' },
      { label: 'quoted JSON string with unicode', input: '"\\u4f60\\u597d\\n\\u4e16\\u754c"', expectedText: '你好\n世界' },
      { label: 'quoted JSON Windows path', input: '"C:\\\\Users\\\\Alice\\\\notes.txt"', expectedText: 'C:\\Users\\Alice\\notes.txt' },
      { label: 'unquoted escaped JSON object', input: '{\\"user\\":\\"nami\\",\\"role\\":\\"admin\\"}', expectedText: '{"user":"nami","role":"admin"}', expectJson: true },
      { label: 'unquoted escaped JSON array', input: '[{\\"id\\":1},{\\"id\\":2}]', expectedText: '[{"id":1},{"id":2}]', expectJson: true },
      { label: 'unquoted escaped log with n/t/quote', input: 'line1\\nline2\\t\\"ok\\"', expectedText: 'line1\nline2\t"ok"' },
      { label: 'unquoted single-line stack trace', input: 'Error: boom\\n    at foo (a.ts:10)\\n    at bar (b.ts:20)', expectedText: 'Error: boom\n    at foo (a.ts:10)\n    at bar (b.ts:20)' },
      { label: 'unquoted CRLF log', input: '2026-11-25 INFO start\\r\\n2026-11-25 INFO done', expectedText: '2026-11-25 INFO start\r\n2026-11-25 INFO done' },
      { label: 'unquoted prose with apostrophes and newlines', input: "Don't panic\\nIt's working\\nAll good", expectedText: "Don't panic\nIt's working\nAll good" },
      { label: 'unquoted escaped SQL', input: 'SELECT *\\nFROM users\\nWHERE active = 1', expectedText: 'SELECT *\nFROM users\nWHERE active = 1' },
      { label: 'unquoted escaped HTML fragment', input: '<p class=\\"title\\">Hello</p>\\n<p>World</p>', expectedText: '<p class="title">Hello</p>\n<p>World</p>' },
      { label: 'unquoted key-value escaped quotes', input: 'title=\\"Nami\\" status=\\"ok\\"', expectedText: 'title="Nami" status="ok"' },
    ];

    for (const item of positiveCases) {
      const result = analyzeSmartDetail(item.input);
      expect(result, `expected positive escape match for: ${item.label}`).toEqual({
        kind: 'decoded',
        encoding: 'escape',
      });
      const resolved = resolveSmartDecoded(item.input, 'escape');
      expect(resolved, `expected resolved escape match for: ${item.label}`).toMatchObject({
        encoding: 'escape',
        text: item.expectedText,
      });
      if (item.expectJson && resolved) {
        expect(resolved.jsonPretty).not.toBeNull();
      }
    }

    const negativeCases: Array<{ label: string; input: string }> = [
      {
        label: 'single-line osascript command with escaped HTML quotes',
        input: 'osascript -l JavaScript -e \'ObjC.import("AppKit"); const pb = $.NSPasteboard.generalPasteboard; pb.clearContents; pb.setStringForType("Nami HTML 富文本验证", "public.utf8-plain-text"); pb.setStringForType("<p><strong>Nami</strong> <em>HTML 富文本</em>验证 — <a href=\\"https://example.com\\">示例链接</a></p>", "public.html");\'',
      },
      {
        label: 'multi-line zsh script with escaped quotes and RTF',
        input: [
          '#!/bin/zsh',
          'set -e',
          'echo "Writing 4 exact text types..."',
          'osascript -l JavaScript -e \'item.setStringForType("<a href=\\"https://example.com\\">link</a>", "public.html");\'',
          'osascript -l JavaScript -e \'item.setStringForType("{\\\\rtf1\\\\ansi {\\\\b Nami} Sample}", "public.rtf");\'',
          'echo "Done!"',
        ].join('\n'),
      },
      { label: 'curl command with escaped JSON payload', input: 'curl -X POST https://api.example.com/v1 -H "Content-Type: application/json" -d "{\\"name\\":\\"nami\\"}"' },
      { label: 'JS console.log with escaped quote and newline', input: 'console.log("Hello \\"world\\"\\nDone\\n");' },
      { label: 'TS const with double-quoted escapes', input: 'const msg = "line1\\nline2\\tvalue";' },
      { label: 'TS const with single-quoted escapes', input: "const msg = 'line1\\nline2\\tvalue';" },
      { label: 'shell printf double-quoted', input: 'printf "line1\\nline2\\n"' },
      { label: 'shell printf single-quoted', input: "printf 'line1\\nline2\\n'" },
      { label: 'shell echo -e single-quoted', input: "echo -e 'a\\nb\\tc'" },
      { label: 'python3 -c command', input: 'python3 -c \'print("a\\nb\\tc")\'' },
      { label: 'git commit with escaped quotes', input: 'git commit -m "Fix \\"quote\\" and \\n handling"' },
      { label: 'awk command with tab and newline', input: 'awk \'{print $1 "\\t" $2 "\\n"}\'' },
      { label: 'function call with single-quoted literal', input: "notify('Step 1\\nStep 2\\nDone');" },
      { label: 'standalone single-quoted literal', input: "'hello\\nworld\\n'" },
      { label: 'multi-line TypeScript function with escapes', input: 'function greet() {\n  const s = "a\\nb\\n\\"c\\"";\n  return s;\n}' },
      { label: 'multi-line JS file with unicode constants', input: 'const NBSP = "\\u00a0";\nconst ZWSP = "\\u200b";\nexport const clean = (s: string) => s.replace(NBSP, " ");' },
      { label: 'single-line JS const with single unicode escape (single-quoted)', input: "const NBSP = '\\u00a0';" },
      { label: 'single-line JS const with single unicode escape (double-quoted)', input: 'const NBSP = "\\u00a0";' },
      { label: 'multi-line shebang script with unicode escapes', input: '#!/bin/zsh\necho \\u4f60\\u597d' },
      { label: 'multi-line markdown mentioning escapes', input: 'Formatting rules:\nUse \\n for line break\nUse \\t for tab' },
      { label: 'single-line prose mentioning \\n and \\t', input: 'Use \\n for newline and \\t for tab.' },
      { label: 'single-line prose mentioning \\r\\n and \\n', input: 'Convert \\r\\n to \\n before saving.' },
      { label: 'Windows path with standard escape letters', input: 'C:\\new\\temp\\file.txt' },
      { label: 'embedded Windows path with standard escape letters', input: 'path=C:\\new\\temp\\file.txt' },
      { label: 'UNC path', input: '\\\\server\\share\\file' },
      { label: 'regex literal', input: '/^\\d+\\s+\\w+$/' },
      { label: 'plain double backslashes', input: 'foo\\\\bar\\\\baz' },
      { label: 'LaTeX frac and text', input: '\\frac{1}{2} + \\text{hello} + \\text{world}' },
      { label: 'raw RTF source', input: '{\\rtf1\\ansi {\\b Nami} \\tab ok}' },
      { label: 'single weak escape only', input: 'foo\\nbar' },
      { label: 'single quote escape plus backslash', input: 'a \\" b \\\\ c' },
      { label: 'non-printable control unicode escape', input: '\\u0007' },
    ];

    for (const item of negativeCases) {
      const result = analyzeSmartDetail(item.input);
      expect(result?.kind === 'decoded' && result.encoding === 'escape', `unexpected escape match for: ${item.label}`).toBe(false);
    }

    // Valid JSON containing escapes stays classified as JSON, not Unescaped.
    expect(analyzeSmartDetail('{"msg":"line1\\nline2"}')?.kind).toBe('json');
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

  it('recognizes TSV and RFC 4180 CSV tables lazily with strict false-positive and size/dimension guards', () => {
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

    // 2) Single-row TSV (>= 3 columns) for copying a single Excel row for cell-by-cell form filling.
    const singleRowTsv = 'Alice\t13800138000\talice@example.com\t91110000123456789X';
    expect(analyzeSmartDetail(singleRowTsv)).toEqual({ kind: 'table', format: 'tsv', rowCount: 1, colCount: 4 });
    expect(parseTableData(singleRowTsv, 'tsv')).toMatchObject({
      hasHeader: false,
      rows: [['Alice', '13800138000', 'alice@example.com', '91110000123456789X']],
    });

    // 3) Multi-line pure data TSV without header (first row starts with numeric/data values).
    const dataOnlyTsv = '1001\t2026-12-13\t99.50\n1002\t2026-12-14\t128.00';
    expect(analyzeSmartDetail(dataOnlyTsv)).toEqual({ kind: 'table', format: 'tsv', rowCount: 2, colCount: 3 });
    expect(parseTableData(dataOnlyTsv, 'tsv')?.hasHeader).toBe(false);

    // 4) RFC 4180 CSV with quoted commas, escaped quotes (""), and embedded newlines.
    const quotedCsv = [
      'id,company,location,note',
      '101,"Acme, Inc.","San Francisco, CA","Line 1\n""Quoted"" Line 2"',
      '102,Nami Labs,Tokyo,Active',
    ].join('\n');
    expect(analyzeSmartDetail(quotedCsv)).toEqual({ kind: 'table', format: 'csv', rowCount: 3, colCount: 4 });
    expect(parseTableData(quotedCsv, 'csv')).toEqual({
      format: 'csv',
      hasHeader: true,
      rows: [
        ['id', 'company', 'location', 'note'],
        ['101', 'Acme, Inc.', 'San Francisco, CA', 'Line 1\n"Quoted" Line 2'],
        ['102', 'Nami Labs', 'Tokyo', 'Active'],
      ],
    });

    // 5) 3-row 2-column CSV is accepted, while 2-row 2-column prose is rejected.
    const kvCsv = 'key,value\nhost,localhost\nport,5432';
    expect(analyzeSmartDetail(kvCsv)).toEqual({ kind: 'table', format: 'csv', rowCount: 3, colCount: 2 });

    // 6) Strict false-positive guards: single-line CSV, 2x2 prose, indented code, mixed prose+TSV, unclosed quotes.
    for (const nonTable of [
      'apple, banana, cherry',
      'Hello, world.\nThis is fine, thanks.',
      'Hi Alice, welcome to the team.\nPlease check the doc, thanks.\nBest regards, Bob.',
      '\tconst a = 1;\n\tconst b = 2;',
      'key\tvalue',
      'const a = foo(1, 2);\nconst b = bar(3, 4);\nconst c = baz(5, 6);',
      'a,b,c\n"unclosed,2,3',
      'Title line\nCol1\tCol2\tCol3\n1\t2\t3\nFooter paragraph.',
    ]) {
      expect(analyzeSmartDetail(nonTable)?.kind === 'table', nonTable).toBe(false);
    }

    // 7) Hard upper bounds: > 65,536 chars, > 200 rows, and > 30 cols are rejected cleanly.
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

    // 1) `$ curl ...` (space only) works identically in list, detail smart, and lazy request parser (including zero-width noise).
    for (const promptCurl of [
      '$ curl -X POST https://api.example.com/v1 -H "Accept: application/json"',
      '\u200B$ curl -X POST https://api.example.com/v1 -H "Accept: application/json"',
    ]) {
      assertAligned(promptCurl, 'curl', 'curl');
      expect(parseCurlRequest(promptCurl)).toMatchObject({
        method: 'POST',
        url: 'https://api.example.com/v1',
      });
    }
    // `$\\tcurl ...` is a TSV row, NOT a shell prompt cURL.
    assertAligned('$\tcurl -X POST https://api.example.com/v1\tok', 'table', 'table');

    // 2) Structured types (curl / table / markdown) are never hijacked by decoded (url / html).
    assertAligned(
      'curl -X GET "https://api.example.com/search?q=hello%20world&tag=%E4%B8%AD%E6%96%87" -H "Accept: application/json"',
      'curl',
      'curl',
    );
    assertAligned(
      '# Pricing &amp; Plans\n- Starter &mdash; $9/mo\n- **Pro** &rarr; $29/mo',
      'markdown',
      'markdown',
    );
    assertAligned(
      'Company,Note,Status\n"R&amp;D Lab","A &amp; B",Active\n"Design","C &amp; D",Done',
      'table',
      'table',
    );
    assertAligned('Home\t%2Fdocs%2Fintro\tWelcome', 'table', 'table');
    assertAligned('Name\tNote\tExtra\nAlice\tA &amp; B &amp; C\t\n', 'table', 'table');

    // 3) Cron beats math on valid cron syntax such as step/range expressions, while `2 * 3 * 4` stays math.
    assertAligned('0/5 * 1 * 2', 'time', 'cron');
    assertAligned('1-2 * 3-4 * 5', 'time', 'cron');
    assertAligned('2 * 3 * 4', 'math', 'math');

    // 4) TSV rows whose header starts with JS/Rust/SQL/CLI keywords must classify as table in both list and detail.
    for (const keywordTsv of [
      'type\tname\tprice\nPro\tPlan A\t29',
      'mod\towner\tstatus\nauth\tAlice\tok',
      'go\tlist\tcount\n1\t2\t3',
      'select\titem\tfrom\tqty\n1\tBook\tCN\t2',
      'sudo\tgit status\tok',
      '$\tgit status\t100',
      'docker compose\tup\tprod',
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
      { name: 'markdown', raw: '# Release Notes\n\n- **Fast** build', item: 'markdown', group: 'docsUtilities', expectedMatch: 'markdown', expectedSmartKind: 'markdown' },
      { name: 'table', raw: 'Name,Role\nAlice,Engineer\nBob,Designer', item: 'table', group: 'docsUtilities', expectedMatch: 'table', expectedSmartKind: 'table' },
      { name: 'timestamp', raw: '1700000000', item: 'dateTime', group: 'docsUtilities', expectedMatch: 'time', expectedSmartKind: 'timestamp' },
      { name: 'datetime', raw: '2026-12-14', item: 'dateTime', group: 'docsUtilities', expectedMatch: 'time', expectedSmartKind: 'datetime' },
      { name: 'math', raw: '(128 + 256) * 2', item: 'math', group: 'docsUtilities', expectedMatch: 'math', expectedSmartKind: 'math' },
      { name: 'unit', raw: '536870912 B', item: 'math', group: 'docsUtilities', expectedMatch: 'math', expectedSmartKind: 'unit' },
      { name: 'urlParams', raw: 'https://example.com/search?q=nami&utm_source=x', item: 'urlParams', group: 'urls', expectedMatch: 'link', expectedSmartKind: 'url' },
      { name: 'inlineImage', raw: 'data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%3E%3Ccircle%20r%3D%224%22%2F%3E%3C%2Fsvg%3E', item: 'inlineImage', group: 'imagesColors', expectedMatch: 'imageData', expectedSmartKind: 'imageData' },
      { name: 'color', raw: '#3b82f6', item: 'color', group: 'imagesColors', expectedMatch: 'color', expectedSmartKind: 'color' },
      { name: 'json', raw: '{"name":"Nami","ok":true}', item: 'json', group: 'devDebugging', expectedMatch: 'json', expectedSmartKind: 'json' },
      { name: 'xml', raw: '<plist version="1.0"><dict><key>App</key><string>Nami</string></dict></plist>', item: 'json', group: 'devDebugging', expectedMatch: 'code', expectedSmartKind: 'xml' },
      { name: 'curl', raw: 'curl -X POST https://api.example.com/v1/items -H "Accept: application/json"', item: 'curl', group: 'devDebugging', expectedMatch: 'curl', expectedSmartKind: 'curl' },
      { name: 'decoded', raw: 'First line\\nSecond line\\tThird', item: 'decoded', group: 'devDebugging', expectedMatch: 'plain', expectedSmartKind: 'decoded' },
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
  });

  it('parses data, duration, temperature, length, and weight units while blocking false positives', () => {
    expect(parseSmartUnit('536870912 B')).toEqual({
      kind: 'unit',
      category: 'data',
      rows: [
        { key: 'binary', labelKey: 'clipboardUnitBinary', value: '512 MiB' },
        { key: 'decimal', labelKey: 'clipboardUnitDecimal', value: '536.87 MB' },
      ],
    });
    expect(parseSmartUnit('2 GiB')).toMatchObject({
      kind: 'unit',
      category: 'data',
      rows: [
        { key: 'decimal', value: '2.15 GB' },
        { key: 'bytes', value: '2147483648 B' },
      ],
    });
    expect(parseSmartUnit('PT1H30M')).toEqual({
      kind: 'unit',
      category: 'duration',
      rows: [
        { key: 'duration', labelKey: 'clipboardUnitDuration', value: '1h 30m' },
        { key: 'seconds', labelKey: 'clipboardUnitSeconds', value: '5400 s' },
        { key: 'milliseconds', labelKey: 'clipboardUnitMilliseconds', value: '5400000 ms' },
      ],
    });
    expect(parseSmartUnit('86400s')).toMatchObject({
      kind: 'unit',
      category: 'duration',
      rows: [
        { key: 'duration', value: '1d' },
        { key: 'milliseconds', value: '86400000 ms' },
        { key: 'iso', value: 'P1D' },
      ],
    });
    expect(parseSmartUnit('72 °F')).toEqual({
      kind: 'unit',
      category: 'temperature',
      rows: [
        { key: 'celsius', labelKey: 'clipboardUnitCelsius', value: '22.22 °C' },
        { key: 'kelvin', labelKey: 'clipboardUnitKelvin', value: '295.37 K' },
      ],
    });
    expect(parseSmartUnit('-40 °C')).toMatchObject({
      kind: 'unit',
      category: 'temperature',
      rows: [
        { key: 'fahrenheit', value: '-40 °F' },
        { key: 'kelvin', value: '233.15 K' },
      ],
    });
    expect(parseSmartUnit('300 K')).toMatchObject({
      kind: 'unit',
      category: 'temperature',
      rows: [
        { key: 'celsius', value: '26.85 °C' },
        { key: 'fahrenheit', value: '80.33 °F' },
      ],
    });
    expect(parseSmartUnit('180 cm')).toMatchObject({
      kind: 'unit',
      category: 'length',
      rows: [
        { key: 'in', value: '70.87 in' },
        { key: 'ft', value: '5.91 ft' },
        { key: 'm', value: '1.8 m' },
      ],
    });
    expect(parseSmartUnit('10 m')).toMatchObject({ kind: 'unit', category: 'length' });
    expect(parseSmartUnit('500g')).toMatchObject({ kind: 'unit', category: 'weight' });
    expect(parseSmartUnit('15 lb')).toMatchObject({ kind: 'unit', category: 'weight' });

    for (const nonUnit of [
      '2D',
      '3D',
      '4d',
      '5G',
      '10K',
      '10H',
      '10m',
      '100C',
      '100F',
      '10w',
      '10b',
      '-5 GB',
      '-300 °C',
      'PT',
      'P',
    ]) {
      expect(analyzeSmartDetail(nonUnit), nonUnit).toBeNull();
    }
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

  it('keeps L1 and L2 aligned across newly extended timestamps, cron, IPv6, units, and XML', () => {
    const check = (text: string, expectedMatch: string, expectedSmartKind: string) => {
      expect(recognizeClipboardText(text).match.kind, `L1:${text}`).toBe(expectedMatch);
      expect(analyzeDetailText(text).smart?.kind, `L2:${text}`).toBe(expectedSmartKind);
    };
    check('1700000000500123', 'time', 'timestamp');
    check('1700000000500123456', 'time', 'timestamp');
    check('*/10 * * * * *', 'time', 'cron');
    check('2001:db8::/32', 'ip', 'ip');
    check('::1', 'ip', 'ip');
    check('fe80::1', 'ip', 'ip');
    check('536870912 B', 'math', 'unit');
    check('PT1H30M', 'math', 'unit');
    check('-40 °C', 'math', 'unit');
    check('.5 kg', 'math', 'unit');
    check('<root><item>ok</item></root>', 'code', 'xml');
  });
});
