import { describe, expect, it } from 'vitest';
import goldenMatrix from '../../tests/fixtures/clipboard-text-classification.json';
import { recognizeClipboardText } from './contentRecognition';
import { mayHaveTextOpenTarget, normalizeTextOpenTargetKind } from './openTarget';
import {
  BARE_DOMAIN_TLDS,
  classifyClipboardTextSubtype,
  extractTruncatedLinkDisplay,
} from './textClassify';

describe('clipboard L1 text content recognition', () => {
  it('matches the shared cross-language golden classification matrix verbatim', () => {
    expect(goldenMatrix.cases.length).toBeGreaterThan(50);
    for (const entry of goldenMatrix.cases) {
      const subtype = classifyClipboardTextSubtype(entry.input);
      expect(subtype ?? null, `subtype for ${JSON.stringify(entry.input)}`).toBe(entry.subtype);

      const recognized = recognizeClipboardText(entry.input);
      if (entry.subtype === 'link') {
        expect(recognized.match.kind, entry.input).toBe('link');
        if (recognized.match.kind === 'link') {
          expect(recognized.match.httpPreviewable, entry.input).toBe(entry.httpPreviewable);
          if (entry.canonicalHost) {
            expect(recognized.match.canonicalHost, entry.input).toBe(entry.canonicalHost);
          }
          expect(
            recognized.leading + recognized.match.prefix + recognized.match.host + recognized.match.rest + recognized.trailing,
            entry.input,
          ).toBe(entry.input);
        }
      } else if (entry.subtype === 'email') {
        expect(recognized.match.kind, entry.input).toBe('email');
        if (recognized.match.kind === 'email') {
          expect(
            `${recognized.leading}${recognized.match.prefix}${recognized.match.local}@${recognized.match.domain}${recognized.trailing}`,
            entry.input,
          ).toBe(entry.input);
        }
      } else if (entry.subtype === 'color') {
        expect(recognized.match.kind, entry.input).toBe('color');
      } else {
        expect(
          recognized.match.kind === 'plain' || recognized.match.kind === 'code',
          `expected plain/code for ${JSON.stringify(entry.input)}, got ${recognized.match.kind}`,
        ).toBe(true);
      }

      expect(
        mayHaveTextOpenTarget(entry.input),
        `mayHaveTextOpenTarget for ${JSON.stringify(entry.input)}`,
      ).toBe(entry.openTarget !== null);
    }

    for (const blocked of [
      'app', 'at', 'be', 'by', 'cc', 'do', 'email', 'host', 'id', 'in', 'info', 'is', 'it',
      'link', 'md', 'ml', 'mov', 'my', 'name', 'no', 'page', 'pl', 'pub', 'py', 'rs', 'run',
      'sh', 'so', 'store', 'to', 'top', 'zip',
    ]) {
      expect(BARE_DOMAIN_TLDS.has(blocked), `${blocked} must stay excluded`).toBe(false);
    }
  });

  it('extracts host and preview eligibility from backend-verified links truncated at 256 chars', () => {
    const truncatedWiki = `https://en.wikipedia.org/wiki/Rust_(${'a'.repeat(220)}`;
    const wikiParts = extractTruncatedLinkDisplay(truncatedWiki);
    expect(wikiParts).toMatchObject({
      prefix: 'https://',
      host: 'en.wikipedia.org',
      canonicalHost: 'en.wikipedia.org',
      httpPreviewable: true,
    });
    expect(wikiParts!.leading + wikiParts!.prefix + wikiParts!.host + wikiParts!.rest + wikiParts!.trailing).toBe(truncatedWiki);

    const truncatedFtp = `ftp://ftp.example.com/archive/${'b'.repeat(230)}`;
    expect(extractTruncatedLinkDisplay(truncatedFtp)).toMatchObject({
      prefix: 'ftp://',
      host: 'ftp.example.com',
      canonicalHost: 'ftp.example.com',
      httpPreviewable: false,
    });

    const truncatedBare = `github.com/aihaipeng/nami/blob/${'c'.repeat(230)}(`;
    expect(extractTruncatedLinkDisplay(truncatedBare)).toMatchObject({
      prefix: '',
      host: 'github.com',
      canonicalHost: 'github.com',
      httpPreviewable: true,
    });
  });

  it('recognizes valid CSS colors and marks translucent colors for checkerboard preview', () => {
    expect(recognizeClipboardText('#09f').match).toEqual({ kind: 'color', cssColor: '#09f', hasAlpha: false });
    expect(recognizeClipboardText('  #1A2b3C  ')).toEqual({
      leading: '  ',
      trimmed: '#1A2b3C',
      trailing: '  ',
      match: { kind: 'color', cssColor: '#1a2b3c', hasAlpha: false },
    });
    expect(recognizeClipboardText('#ff0088cc').match).toEqual({ kind: 'color', cssColor: '#ff0088cc', hasAlpha: true });
    expect(recognizeClipboardText('#ff0088ff').match).toEqual({ kind: 'color', cssColor: '#ff0088ff', hasAlpha: false });
    expect(recognizeClipboardText('#f08a').match).toEqual({ kind: 'color', cssColor: '#f08a', hasAlpha: true });
    expect(recognizeClipboardText('rgb(255, 128, 0)').match).toEqual({ kind: 'color', cssColor: 'rgb(255 128 0)', hasAlpha: false });
    expect(recognizeClipboardText('rgba(255, 128, 0, 0.4)').match).toEqual({ kind: 'color', cssColor: 'rgb(255 128 0 / 0.4)', hasAlpha: true });
    expect(recognizeClipboardText('rgb(100% 50% 0% / 50%)').match).toEqual({ kind: 'color', cssColor: 'rgb(100% 50% 0% / 50%)', hasAlpha: true });
    expect(recognizeClipboardText('hsl(210, 50%, 40%)').match).toEqual({ kind: 'color', cssColor: 'hsl(210deg 50% 40%)', hasAlpha: false });
    expect(recognizeClipboardText('hsla(210deg 50% 40% / 0.8)').match).toEqual({ kind: 'color', cssColor: 'hsl(210deg 50% 40% / 0.8)', hasAlpha: true });
    expect(recognizeClipboardText('oklch(0.65 0.18 250)').match).toEqual({ kind: 'color', cssColor: 'oklch(0.65 0.18 250deg)', hasAlpha: false });
    expect(recognizeClipboardText('oklch(65% 0.18 250 / 80%)').match).toEqual({ kind: 'color', cssColor: 'oklch(65% 0.18 250deg / 80%)', hasAlpha: true });
  });

  it('rejects out-of-range, numeric 4-digit references, named words, and injected color strings', () => {
    for (const value of [
      '#2026',
      '#8080',
      '#12345',
      '#gggggg',
      'red',
      'orange',
      'rgb(256, 0, 0)',
      'rgb(10, 20)',
      'rgb(10, 20, 30, 1.5)',
      'hsl(210, 120%, 40%)',
      'oklch(1.5 0.2 240)',
      'oklch(0.5, 0.2, 240)',
      '#ff0000; background: url(https://evil.test)',
      'rgb(0, 0, 0)\n#fff',
    ]) {
      expect(recognizeClipboardText(value).match.kind, value).toBe('plain');
    }
  });

  it('recognizes single links and emails matching backend open_target rules while preserving exact text slices', () => {
    const cases: Array<[
      string,
      | { kind: 'link'; prefix: string; host: string; rest: string; canonicalHost: string; httpPreviewable: boolean }
      | { kind: 'email'; prefix: string; local: string; domain: string },
    ]> = [
      [
        'https://github.com/aihaipeng/nami?tab=code#readme',
        { kind: 'link', prefix: 'https://', host: 'github.com', rest: '/aihaipeng/nami?tab=code#readme', canonicalHost: 'github.com', httpPreviewable: true },
      ],
      [
        'http://localhost:5173/settings',
        { kind: 'link', prefix: 'http://', host: 'localhost:5173', rest: '/settings', canonicalHost: 'localhost', httpPreviewable: true },
      ],
      [
        'www.example.test/abc',
        { kind: 'link', prefix: '', host: 'www.example.test', rest: '/abc', canonicalHost: 'www.example.test', httpPreviewable: true },
      ],
      [
        'github.com/aihaipeng/nami',
        { kind: 'link', prefix: '', host: 'github.com', rest: '/aihaipeng/nami', canonicalHost: 'github.com', httpPreviewable: true },
      ],
      [
        'ftp://ftp.example.com/pub',
        { kind: 'link', prefix: 'ftp://', host: 'ftp.example.com', rest: '/pub', canonicalHost: 'ftp.example.com', httpPreviewable: false },
      ],
      [
        'HTTPS://Docs.Example.Test',
        { kind: 'link', prefix: 'HTTPS://', host: 'Docs.Example.Test', rest: '', canonicalHost: 'docs.example.test', httpPreviewable: true },
      ],
      ['a+b@example.test', { kind: 'email', prefix: '', local: 'a+b', domain: 'example.test' }],
      ['mailto:team@example.com', { kind: 'email', prefix: 'mailto:', local: 'team', domain: 'example.com' }],
    ];
    for (const [input, expected] of cases) {
      const result = recognizeClipboardText(input);
      expect(result.match).toEqual(expected);
      if (result.match.kind === 'link') {
        expect(result.leading + result.match.prefix + result.match.host + result.match.rest + result.trailing).toBe(input);
      } else if (result.match.kind === 'email') {
        expect(`${result.leading}${result.match.prefix}${result.match.local}@${result.match.domain}${result.trailing}`).toBe(input);
      }
    }

    for (const rejected of [
      'example.test',
      'README.md',
      'main.rs',
      'dev.py',
      'user.id',
      'react@19.3.1',
      'http://12345',
      'https://example.com)',
      'see https://example.test',
      'https://example.test\nappendix',
      'https:///example.test',
      'https://user:pass@example.test',
      'file:///tmp/test',
      'javascript:alert(1)',
      'mailto:a@example.test?bcc=x',
      'a@example.test,b@example.test',
      'a..b@example.test',
      'www.localhost',
    ]) {
      expect(recognizeClipboardText(rejected).match.kind, rejected).toBe('plain');
    }
  });

  it('recognizes JSON, code, SQL, markup, and CLI commands without false-positiving on prose', () => {
    for (const code of [
      '{"name":"nami","version":2}',
      '{\n  "name": "nami",\n  "truncated": "long value without closing brace',
      '[1, 2, 3]',
      'import { useState } from "react";',
      'const total = items.reduce((sum, item) => sum + item.price, 0);',
      'pub fn compute_window_origin(mode: WindowPositionMode) -> ScreenPoint {',
      'SELECT id, text FROM clipboard_records WHERE is_pinned = 1;',
      'git commit -m "Add L1 recognition"',
      'cargo test --manifest-path src-tauri/Cargo.toml',
      'curl -s https://api.example.test/v1/health',
      '<div class="card"><span>Hello</span></div>',
      '.history-row { border-radius: 10px; }',
      'if (ready) {\n  runTask(item);\n  done = true;\n}',
    ]) {
      expect(recognizeClipboardText(code).match.kind, code).toBe('code');
    }

    for (const prose of [
      'Hello world',
      '今天下午三点开会，记得带上设计稿。',
      'Meeting notes:\n  Time: 10:00\n  Owner: Alice',
      'go to the store and buy milk',
      'find a good place for lunch',
      'make sure the window stays centered',
      'docker is a container tool',
      '[1]',
      'First line of a note.\nSecond line of a note.\nThird line of a note.',
      // Technical document / Markdown / Typora rendered plain text with an embedded code block and `::` symbol must stay plain text.
      [
        'Nami Rich Text Preview Max Threshold Test (256 KB)',
        '用于测试 Nami 详情页渲染富文本 HTML 在最大预览阈值下的性能、内存与排版表现。',
        '第 1 节：富文本渲染与表格、代码、列表压测',
        '一级列表项 1.1：关键指标 — 清洗耗时、DOM 节点数、首帧绘制延迟',
        '二级列表项 1.1.a：包含 const threshold = 256 * 1024; 等代码片段',
        '编号\t模块\t阈值说明\t状态',
        '1-A\trich_text::sanitize_html\t原始上限 1 MB，预览上限 256 KB\tActive',
        '1-B\tClipboardRichText\t前端 DOMParser 二次清洗与对比度适配\tTesting',
        '',
        'export function benchmarkSection1(input: string): { bytes: number; lines: number } {',
        '  const bytes = new TextEncoder().encode(input).length;',
        '  return { bytes, lines: 1 };',
        '}',
      ].join('\n'),
    ]) {
      expect(recognizeClipboardText(prose).match.kind, prose).toBe('plain');
    }
  });

  it('fast-rejects non-target text summaries while never missing openable links, emails, or file paths', () => {
    for (const candidate of [
      'https://example.test/path',
      '  http://localhost:8080  ',
      'www.example.test/abc',
      'github.com/aihaipeng/nami',
      'ftp://ftp.example.com/pub',
      'mailto:team@example.com',
      'a+b@example.test',
      '/Users/demo/My File.png',
      'C:\\Users\\demo\\file.txt',
      '\\\\server\\share\\doc.pdf',
      'https://example.test\n',
      ' '.repeat(256),
      `${' '.repeat(252)}http`,
      `${' '.repeat(200)}${'a'.repeat(56)}`,
    ]) {
      expect(mayHaveTextOpenTarget(candidate), candidate).toBe(true);
    }

    for (const rejected of [
      '',
      '   ',
      'Hello world',
      'example.test',
      'README.md',
      'react@19.3.1',
      '//example.com/path',
      'see https://example.test',
      'https://example.test\nsecond line',
      '{"app":"Nami"}',
      '#ff0088',
      `   Hello world ${'a'.repeat(245)}`,
    ]) {
      expect(mayHaveTextOpenTarget(rejected), rejected).toBe(false);
    }

    expect(normalizeTextOpenTargetKind('link')).toBe('link');
    expect(normalizeTextOpenTargetKind('email')).toBe('email');
    expect(normalizeTextOpenTargetKind('file')).toBe('file');
    expect(normalizeTextOpenTargetKind('files')).toBeNull();
    expect(normalizeTextOpenTargetKind(null)).toBeNull();
  });
});
