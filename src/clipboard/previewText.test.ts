import { describe, expect, it } from 'vitest';
import {
  countUnicodeScalars,
  formatListTitle,
  hasAtLeastUnicodeScalars,
  PREVIEW_MAX_PARAGRAPH_BYTES,
  PREVIEW_MAX_TOTAL_BYTES,
  splitLargeDetailChunks,
  splitMiddleTruncate,
  stripUnsafeTitleScalars,
  truncatePreviewByParagraphBytes,
} from './previewText';
import { truncateScalars } from './useClipboard';

describe('previewText (Maccy 2.8.0 alignment)', () => {
  it('returns short text untouched via fast path and keeps multi-paragraph documents when each paragraph fits', () => {
    const short = 'Hello Nami\tWorld';
    expect(truncatePreviewByParagraphBytes(short)).toEqual({ text: short, truncated: false });

    // 25 paragraphs × 2,000 bytes = 50,000 bytes total, but each paragraph <= 10,000 bytes.
    const multi = Array.from({ length: 25 }, (_, i) => `p${i}: ${'a'.repeat(1990)}`).join('\n');
    expect(truncatePreviewByParagraphBytes(multi)).toEqual({ text: multi, truncated: false });
  });

  it('truncates at the first paragraph exceeding 10,000 UTF-8 bytes without splitting multibyte scalars or surrogate pairs', () => {
    const prefix = 'Header line\n';
    const longAscii = `${prefix}${'x'.repeat(12_000)}\nTrailing line`;
    const asciiResult = truncatePreviewByParagraphBytes(longAscii);
    expect(asciiResult.truncated).toBe(true);
    expect(asciiResult.text).toBe(`${prefix}${'x'.repeat(PREVIEW_MAX_PARAGRAPH_BYTES)}`);

    // Each Chinese character is 3 UTF-8 bytes: 10,000 / 3 = 3,333 chars (9,999 bytes).
    const longZh = '汉'.repeat(4_000);
    const zhResult = truncatePreviewByParagraphBytes(longZh);
    expect(zhResult.truncated).toBe(true);
    expect(zhResult.text.length).toBe(3333);
    expect(new TextEncoder().encode(zhResult.text).length).toBe(9999);

    // Emoji surrogate pair (4 UTF-8 bytes, 2 UTF-16 units) straddling the 10-byte boundary must not produce an unpaired surrogate.
    const emojiEdge = 'abcdefg😀tail'; // 7 ASCII + 4-byte emoji = 11 bytes > 10
    const emojiResult = truncatePreviewByParagraphBytes(emojiEdge, 10);
    expect(emojiResult).toEqual({ text: 'abcdefg', truncated: true });
  });

  it('caps total preview bytes at 256 KiB across multi-paragraph documents on valid UTF-8 scalar boundaries', () => {
    // 60 paragraphs × 5,000 bytes = 300,000+ bytes > 256 KiB, even though each paragraph <= 10,000 bytes.
    const multiOver256k = Array.from({ length: 60 }, (_, i) => `p${String(i).padStart(2, '0')}: ${'a'.repeat(4_995)}`).join('\n');
    const totalResult = truncatePreviewByParagraphBytes(multiOver256k);
    expect(totalResult.truncated).toBe(true);
    expect(new TextEncoder().encode(totalResult.text).length).toBeLessThanOrEqual(PREVIEW_MAX_TOTAL_BYTES);
    expect(new TextEncoder().encode(totalResult.text).length).toBeGreaterThan(PREVIEW_MAX_TOTAL_BYTES - 10);

    // Surrogate pair and CRLF straddling custom maxTotalBytes must not split code points or CRLF.
    const emojiAtTotal = `${'a'.repeat(8)}\n${'b'.repeat(8)}😀tail`; // 8 + 1 + 8 + 4 = 21 bytes
    const emojiTotalResult = truncatePreviewByParagraphBytes(emojiAtTotal, 100, 19);
    expect(emojiTotalResult).toEqual({ text: `${'a'.repeat(8)}\n${'b'.repeat(8)}`, truncated: true });

    const crlfAtTotal = `${'a'.repeat(8)}\r\n${'b'.repeat(8)}`;
    expect(truncatePreviewByParagraphBytes(crlfAtTotal, 100, 9)).toEqual({ text: 'a'.repeat(8), truncated: true });
  });

  it('resets paragraph byte counts on CRLF and Unicode line separators', () => {
    const sepCases = ['\r\n', '\r', '\u000b', '\u000c', '\u0085', '\u2028', '\u2029'];
    for (const sep of sepCases) {
      const sample = `${'a'.repeat(8)}${sep}${'b'.repeat(8)}`;
      expect(truncatePreviewByParagraphBytes(sample, 10)).toEqual({ text: sample, truncated: false });
    }
  });

  it('strips U+FFFC object replacement scalars from single-line titles without altering normal strings', () => {
    const clean = 'Ordinary title 中文';
    expect(stripUnsafeTitleScalars(clean)).toBe(clean);
    expect(stripUnsafeTitleScalars('图\uFFFC\u0301片\uFFFC标题')).toBe('图\u0301片标题');
  });

  it('formats list titles into dense single lines by folding newlines, indentation, and whitespace runs', () => {
    expect(formatListTitle('First line\nSecond line\nThird line')).toBe('First line Second line Third line');
    expect(formatListTitle('\n\n  \uFFFCLeading line  \r\n  Second line  \n')).toBe('Leading line Second line');
    expect(formatListTitle('Alpha\u2028Beta\t\tGamma')).toBe('Alpha Beta Gamma');
    expect(formatListTitle('   \n\t  ')).toBe('');

    const formattedJson = '{\n    "model": "gpt-4o",\n    "temperature": 0.7,\n    "stream": true\n}';
    expect(formatListTitle(formattedJson)).toBe('{ "model": "gpt-4o", "temperature": 0.7, "stream": true }');

    // Zero-allocation fast path returns clean single-line strings verbatim.
    const clean = 'Ordinary single line title';
    expect(formatListTitle(clean)).toBe(clean);

    // Caps output to maxScalars without splitting surrogate pairs or leaving trailing spaces.
    expect(formatListTitle('hello   world   again', 11)).toBe('hello world');
    expect(formatListTitle('abcde 😀 tail', 7)).toBe('abcde 😀');
    expect(formatListTitle('abcde 😀 tail', 6)).toBe('abcde');
  });

  it('splits long list titles on valid Unicode scalar boundaries for middle truncation', () => {
    expect(splitMiddleTruncate('First line')).toBeNull();
    expect(splitMiddleTruncate('Copied in background')).toBeNull();

    const ascii = 'Nami Rich Text Preview Max Threshold Test (256 KB)';
    const asciiSplit = splitMiddleTruncate(ascii);
    expect(asciiSplit).not.toBeNull();
    expect(asciiSplit![0] + asciiSplit![1]).toBe(ascii);
    expect(asciiSplit![1]).toBe(' Test (256 KB)');

    const cjk = '用于测试 Nami 详情页渲染富文本 HTML 在最大预览阈值下的性能、内存与排版表现。';
    const cjkSplit = splitMiddleTruncate(cjk);
    expect(cjkSplit).not.toBeNull();
    expect(cjkSplit![0] + cjkSplit![1]).toBe(cjk);

    const emoji = 'Alpha 🌊 Beta 🌊 Gamma 🌊 Delta 🌊 Omega';
    const emojiSplit = splitMiddleTruncate(emoji);
    expect(emojiSplit).not.toBeNull();
    expect(emojiSplit![0] + emojiSplit![1]).toBe(emoji);
    // Never leave an unpaired UTF-16 surrogate at the split boundary.
    expect(emojiSplit![0].charCodeAt(emojiSplit![0].length - 1)).not.toBeGreaterThanOrEqual(0xd800);

    // Custom maxTailUnits keeps narrow link path tails compact while remaining lossless.
    const urlRest = '/aihaipeng/nami/blob/main/docs/architecture/clipboard-design-guide';
    const compactSplit = splitMiddleTruncate(urlRest, 10);
    expect(compactSplit).not.toBeNull();
    expect(compactSplit![0] + compactSplit![1]).toBe(urlRest);
    expect(compactSplit![1].length).toBeLessThanOrEqual(11);
  });

  it('chunks large multi-line detail text losslessly while keeping short text unchunked', () => {
    expect(splitLargeDetailChunks('short\ntext')).toBeNull();
    const lines = Array.from({ length: 250 }, (_, i) => `Line ${i}: ${'x'.repeat(80)}`);
    const full = lines.join('\n');
    const chunks = splitLargeDetailChunks(full);
    expect(chunks).not.toBeNull();
    expect(chunks!.length).toBe(4);
    expect(chunks!.map((c) => c.text).join('\n')).toBe(full);
    expect(chunks!.reduce((sum, c) => sum + c.lines, 0)).toBe(250);
  });

  it('counts Unicode scalars and checks scalar thresholds without splitting surrogate pairs', () => {
    expect(countUnicodeScalars('')).toBe(0);
    expect(countUnicodeScalars('hello')).toBe(5);
    expect(countUnicodeScalars('中文🌊😀')).toBe(4);
    expect(countUnicodeScalars('a\uD800b')).toBe(3);

    expect(hasAtLeastUnicodeScalars('', 0)).toBe(true);
    expect(hasAtLeastUnicodeScalars('', 1)).toBe(false);
    // 5 emoji = 10 UTF-16 code units, 5 Unicode scalars.
    const fiveEmoji = '🌊'.repeat(5);
    expect(hasAtLeastUnicodeScalars(fiveEmoji, 5)).toBe(true);
    expect(hasAtLeastUnicodeScalars(fiveEmoji, 6)).toBe(false);
    // Fast-path: 10 ASCII chars >= 5 * 2 guarantees >= 5 scalars.
    expect(hasAtLeastUnicodeScalars('abcdefghij', 5)).toBe(true);
    // Exact 256-scalar boundary with mixed astral emojis.
    const exact256 = '😀'.repeat(128) + 'a'.repeat(128);
    expect(countUnicodeScalars(exact256)).toBe(256);
    expect(hasAtLeastUnicodeScalars(exact256, 256)).toBe(true);
    expect(hasAtLeastUnicodeScalars(exact256.slice(0, -1), 256)).toBe(false);
  });

  it('truncates large Unicode strings to 256 scalars without intermediate array allocation (RC-03)', () => {
    expect(truncateScalars('', 256)).toBe('');
    expect(truncateScalars('hello', 0)).toBe('');
    expect(truncateScalars('hello', 256)).toBe('hello');

    const exact256 = '😀'.repeat(128) + 'a'.repeat(128);
    expect(truncateScalars(exact256, 256)).toBe(exact256);
    expect(truncateScalars(`${exact256}extra`, 256)).toBe(exact256);

    // Astral emoji at scalar index 255 must stay intact without splitting its surrogate pair.
    const straddle = `${'x'.repeat(255)}🚀tail`;
    const truncatedStraddle = truncateScalars(straddle, 256);
    expect(truncatedStraddle).toBe(`${'x'.repeat(255)}🚀`);
    expect(countUnicodeScalars(truncatedStraddle)).toBe(256);

    // 200,000+ scalar input including surrogate pairs returns quickly and matches scalar prefix.
    const huge = `${'🌊a'.repeat(105_000)}`;
    const expectedPrefix = `${'🌊a'.repeat(128)}`;
    const start = performance.now();
    const result = truncateScalars(huge, 256);
    const elapsedMs = performance.now() - start;
    expect(result).toBe(expectedPrefix);
    expect(countUnicodeScalars(result)).toBe(256);
    expect(elapsedMs).toBeLessThan(20);
  });
});
