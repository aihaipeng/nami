import { describe, expect, it } from 'vitest';
import goldenMatrix from '../../tests/fixtures/clipboard-text-classification.json';
import { isTranslatableTextKind, recognizeClipboardText, type RecognizedText } from './contentRecognition';
import { mayHaveTextOpenTarget, normalizeTextOpenTargetKind } from './openTarget';
import { analyzeDetailText, buildSmartImageDataSrc } from './smartDetail';
import { parseSmartColor } from './smartColor';
import {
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
          recognized.match.kind !== 'link'
            && recognized.match.kind !== 'email'
            && recognized.match.kind !== 'color',
          `expected non-structured subtype for ${JSON.stringify(entry.input)}, got ${recognized.match.kind}`,
        ).toBe(true);
      }

      expect(
        mayHaveTextOpenTarget(entry.input),
        `mayHaveTextOpenTarget for ${JSON.stringify(entry.input)}`,
      ).toBe(entry.openTarget !== null);

      const detail = analyzeDetailText(entry.input);
      if (entry.subtype === 'link' || entry.subtype === 'email' || entry.subtype === 'color') {
        expect(detail.recognized.match.kind, `detail kind for ${JSON.stringify(entry.input)}`).toBe(entry.subtype);
      } else {
        expect(
          detail.recognized.match.kind !== 'link'
            && detail.recognized.match.kind !== 'email'
            && detail.recognized.match.kind !== 'color',
          `detail unexpected structured kind for ${JSON.stringify(entry.input)}: ${detail.recognized.match.kind}`,
        ).toBe(true);
      }
    }

    for (const pathWithAt of [
      '/Users/apple/icon@2x.png',
      '~/Desktop/logo@3x.png',
      'C:\\Users\\demo\\icon@2x.png',
    ]) {
      expect(classifyClipboardTextSubtype(pathWithAt), pathWithAt).toBeUndefined();
      expect(recognizeClipboardText(pathWithAt).match.kind, pathWithAt).toBe('filePath');
      expect(analyzeDetailText(pathWithAt).recognized.match.kind, pathWithAt).toBe('filePath');
      expect(mayHaveTextOpenTarget(pathWithAt), pathWithAt).toBe(true);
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

    const truncatedWww = `www.github.com/atheboron/nami/blob/${'c'.repeat(230)}(`;
    expect(extractTruncatedLinkDisplay(truncatedWww)).toMatchObject({
      prefix: '',
      host: 'www.github.com',
      canonicalHost: 'www.github.com',
      httpPreviewable: true,
    });
    expect(extractTruncatedLinkDisplay(`github.com/atheboron/nami/blob/${'c'.repeat(230)}(`)).toBeNull();
    expect(extractTruncatedLinkDisplay(`4.现有解析器的高频边界补全${'a'.repeat(240)}`)).toBeNull();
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
        'https://github.com/atheboron/nami?tab=code#readme',
        { kind: 'link', prefix: 'https://', host: 'github.com', rest: '/atheboron/nami?tab=code#readme', canonicalHost: 'github.com', httpPreviewable: true },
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
      '4.现有解析器的高频边界补全',
      'www.1.中文',
      'MacBook.Pro',
      'github.com/atheboron/nami',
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

  it('distinguishes JSON, terminal commands, SQL, code, tokens, and time/cron without false-positiving on prose', () => {
    for (const json of [
      '{"name":"nami","version":2}',
      '[1, 2, 3]',
      '["alpha"]',
      '[{"id": 1}]',
    ]) {
      expect(recognizeClipboardText(json).match.kind, json).toBe('json');
    }
    for (const truncatedJson of [
      '{\n  "name": "nami",\n  "truncated": "long value without closing brace',
      '[{"id": 1, "title": "demo"',
      '["alpha", "beta", "gamma"',
      '[[1, 2], [3, 4]',
    ]) {
      expect(recognizeClipboardText(truncatedJson, true).match.kind, `truncated: ${truncatedJson}`).toBe('json');
      expect(recognizeClipboardText(truncatedJson, false).match.kind, `untruncated broken: ${truncatedJson}`).not.toBe('json');
    }
    for (const nonJson of [
      '{}',
      '[]',
      '[1]',
      '{"broken":',
      '{"a": 1, "b": undefined}',
    ]) {
      expect(recognizeClipboardText(nonJson, false).match.kind, `non-json: ${nonJson}`).not.toBe('json');
    }

    for (const terminal of [
      '#!/usr/bin/env bash\necho hi',
      'git commit -m "Add L1 recognition"',
      '$ git status -sb',
      'sudo docker compose up -d',
      'npm run build',
      'pnpm install --frozen-lockfile',
      'npx vitest run',
      'cargo test --manifest-path src-tauri/Cargo.toml',
      'curl -s https://api.example.test/v1/health',
      'chmod 755',
      'chmod -R 0644 ./deploy.sh',
      'kubectl get pods -A',
      'ls -la ./src',
      'python3 -m pytest tests/python/',
    ]) {
      expect(recognizeClipboardText(terminal).match.kind, terminal).toBe('terminal');
    }

    for (const sql of [
      'SELECT id, text FROM clipboard_records WHERE is_pinned = 1;',
      'select * from users limit 10',
      'INSERT INTO items (name) VALUES (\'nami\');',
      'UPDATE records SET is_favorite = 1 WHERE id = 42;',
      'DELETE FROM sessions WHERE expired = 1;',
      'CREATE OR REPLACE VIEW active_rows AS SELECT id FROM rows;',
      'ALTER TABLE records ADD COLUMN tag TEXT;',
      'DROP INDEX idx_old;',
      'WITH recent AS (SELECT id FROM logs) SELECT * FROM recent;',
    ]) {
      expect(recognizeClipboardText(sql).match.kind, sql).toBe('sql');
    }

    for (const code of [
      'import { useState } from "react";',
      'const total = items.reduce((sum, item) => sum + item.price, 0);',
      'pub fn compute_window_origin(mode: WindowPositionMode) -> ScreenPoint {',
      '<div class="card"><span>Hello</span></div>',
      '.history-row { border-radius: 10px; }',
      '[data-state="open"] { opacity: 1; }',
      '#include <stdio.h>',
      '@media (prefers-color-scheme: dark) {',
      'if (ready) {\n  runTask(item);\n  done = true;\n}',
      '{\n  const x = compute(a);\n  return x + 1;\n}',
    ]) {
      expect(recognizeClipboardText(code).match.kind, code).toBe('code');
    }

    const toBase64Url = (obj: object) => btoa(JSON.stringify(obj)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    const synthJwtHeader = toBase64Url({ alg: 'HS256', typ: 'JWT' });
    const synthJwtPayload = toBase64Url({ sub: '1234567890', name: 'Synthetic User', iat: 1733227200 });
    const synthJwt = `${synthJwtHeader}.${synthJwtPayload}.synth_sig_0123456789abcdef`;
    const truncatedLongJwt = `${synthJwtHeader}.${'A'.repeat(240)}`.slice(0, 256);

    for (const token of [
      synthJwt,
      '-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n-----END OPENSSH PRIVATE KEY-----',
      '-----BEGIN CERTIFICATE-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A\n-----END CERTIFICATE-----',
      `ssh-ed25519 ${'A'.repeat(48)} demo@local`,
      'Bearer synth_token_value_0123456789abcdef',
      `ghp_${'a'.repeat(36)}`,
      `github_pat_${'b'.repeat(32)}`,
      `sk-${'c'.repeat(32)}`,
      `AIza${'D'.repeat(35)}`,
      'AKIA0123456789ABCDEF',
    ]) {
      expect(recognizeClipboardText(token).match.kind, token).toBe('token');
    }
    expect(recognizeClipboardText(truncatedLongJwt, true).match.kind, 'truncated jwt').toBe('token');
    expect(recognizeClipboardText(truncatedLongJwt, false).match.kind, 'incomplete non-truncated jwt').toBe('plain');

    for (const time of [
      '1733227200',
      '1733227200123',
      '2026-12-03',
      '2026-12-03T20:30:00Z',
      '2026-12-03 20:30:00+08:00',
      '2026/12/03 20:30:15',
      'Thu, 03 Dec 2026 12:30:00 GMT',
      '0 9 * * 1-5',
      '*/15 * * * *',
      '30 8 * jan-jun mon-fri',
    ]) {
      expect(recognizeClipboardText(time).match.kind, time).toBe('time');
    }

    for (const prose of [
      'Hello world',
      '今天下午三点开会，记得带上设计稿。',
      'Meeting notes:\n  Time: 10:00\n  Owner: Alice',
      'go to the store and buy milk',
      'find a good place for lunch',
      'make sure the window stays centered',
      'docker is a container tool',
      'docker compose is a nice tool',
      'select the best option for dinner',
      'update your profile before Friday',
      'Bearer of good news today',
      'sk-1234',
      'eyJnot_a_jwt_because_spaces here',
      'eyJbm90X2pzb259.eyJhIjoxfQ.sig',
      'eyJhbGciOiJIUzI1NiJ9.not_valid_json_payload.sig123456',
      '13800138000',
      '9999999999',
      '2026-02-30',
      '1 2 3 4 5',
      '0 0 30 2 *',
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

  it.each([
    'Select a file from your computer.', 'Select text from the page to translate it.',
    'Select text from clipboard.', 'Select photos, videos and files from your phone.',
    'Delete from favorites', 'go get some coffee', 'go test the new version',
    'git status is clean', 'type your name here', 'package delivered today',
    'import photos from your phone.', 'function keys are not working',
  ])('keeps natural instructions translatable: %s', (text) => {
    expect(recognizeClipboardText(text).match.kind).toBe('plain');
    expect(analyzeDetailText(text).recognized.match.kind).toBe('plain');
  });

  it.each([
    ['SELECT 1;', 'sql'], ['SELECT\tid FROM users;', 'sql'], ['SELECT name FROM users', 'sql'],
    ['go mod tidy', 'terminal'], ['go env GOPATH', 'terminal'], ['go test ./...', 'terminal'], ['go get example.org/tools', 'terminal'], ['git status', 'terminal'],
    ['import type { Row } from \'./types\';', 'code'], ['package main', 'code'], ['import os', 'code'], ['function run() {}', 'code'],
    ['type Config = { version: number }', 'code'], ['::', 'ip'],
    [`ObjectId("6578a1b2c3d4e5f6a7b8c9d0')`, 'plain'],
    ['<svg><title>x</title><g/></svg>', 'imageData'],
    ['<svg width="10" height="10"/>', 'imageData'], ['<svg/>', 'imageData'],
    ['<svg><g></svg>', 'code'], ['<svg><g></path></svg>', 'code'],
    ['data:image/png;base64,SGVsbG8=', 'plain'],
    ['data:image/png;base64,R0lGODlh', 'plain'],
  ])('aligns list and detail recognition for %s', (text, kind) => {
    expect(recognizeClipboardText(text).match.kind).toBe(kind);
    const detail = analyzeDetailText(text);
    expect(detail.recognized.match.kind).toBe(kind);
    if (text.startsWith('<svg') || text.startsWith('data:image/')) {
      expect(detail.smart?.kind === 'imageData').toBe(kind === 'imageData');
    }
  });

  it.each([
    ['.item { color: red; }', 'code'],
    ['#item { display: none }', 'code'],
    ['[data-kind="item"] { --size: 2px;\t}', 'code'],
    [':root { --size: 2px }', 'code'],
    ['div { color: red }', 'code'],
    ['.item { color:; }', 'plain'],
    ['.item { color: red; extra }', 'plain'],
    ['.item { color: red', 'plain'],
  ])('recognizes single-line CSS consistently in the list and detail: %s', (text, kind) => {
    expect(recognizeClipboardText(text).match.kind).toBe(kind);
    expect(analyzeDetailText(text).recognized.match.kind).toBe(kind);
  });

  it('recognizes and rejects long single-line CSS candidates within the preview budget', () => {
    const declaration = `.item { color:${' '.repeat(1_900)}red;`;
    const valid = `${declaration} }`;
    const invalid = `${declaration} extra }`;
    const start = performance.now();
    const kinds = [valid, invalid].map((text) => [
      recognizeClipboardText(text).match.kind,
      analyzeDetailText(text).recognized.match.kind,
    ]);
    const elapsed = performance.now() - start;

    expect(kinds).toEqual([['code', 'code'], ['plain', 'plain']]);
    expect(elapsed).toBeLessThan(250);
  });

  it('preserves long TSV columns and exact outer noise across list and detail', () => {
    const tsv = `${'a'.repeat(2100)}\tValue\nFirst\t123\nSecond\t456`;
    expect(recognizeClipboardText(tsv).match.kind).toBe('table');
    expect(analyzeDetailText(tsv).recognized.match.kind).toBe('table');
    const leading = ' '.repeat(40000) + '\u200b\u0085';
    const trailing = '\u2060' + '\t'.repeat(40000);
    expect(recognizeClipboardText(`${leading}::${trailing}`)).toEqual({
      leading, trimmed: '::', trailing, match: { kind: 'ip' },
    });
  });

  it('validates the image header before providing a preview and preserves the SVG namespace', () => {
    expect(buildSmartImageDataSrc('data:image/png;base64,SGVsbG8=')).toBeNull();
    expect(buildSmartImageDataSrc('data:image/gif;base64,iVBORw0KGgo=')).toBeNull();
    expect(buildSmartImageDataSrc('data:image/png;base64,iVBORw0KGgo==')).toBeNull();
    expect(buildSmartImageDataSrc('<svg><g></svg>')).toBeNull();
    expect(decodeURIComponent(buildSmartImageDataSrc('<svg/>')!)).toContain('<svg xmlns="http://www.w3.org/2000/svg"/>');
  });

  it('classifies a large mixed batch in milliseconds without catastrophic backtracking', () => {
    const longProse = `这是一段用于性能验证的长中文散文记录，${'包含日常对话与标点符号。'.repeat(300)}`;
    const longSelectLike = `SELECT ${'col_a, '.repeat(400)}no_keyword_here`;
    const samples = [
      '今天下午三点开会，记得带上设计稿。',
      'Hello world from clipboard history',
      '{"name":"nami","version":2,"nested":{"ok":true}}',
      'git commit -m "Fast classification"',
      'SELECT id, text FROM clipboard_records WHERE is_pinned = 1;',
      'const total = items.reduce((sum, item) => sum + item.price, 0);',
      '2026-12-03T20:30:00Z',
      '0 9 * * 1-5',
      'Bearer synth_token_value_0123456789abcdef',
      longProse,
      longSelectLike,
    ];
    const cpuUsage = (
      globalThis as {
        process?: {
          cpuUsage?: (prev?: { user: number; system: number }) => { user: number; system: number };
        };
      }
    ).process?.cpuUsage;
    const cpuStart = cpuUsage?.();
    const wallStart = performance.now();
    for (let round = 0; round < 200; round += 1) {
      for (const sample of samples) {
        recognizeClipboardText(sample);
      }
    }
    const elapsedMs = cpuUsage && cpuStart
      ? (() => {
        const delta = cpuUsage(cpuStart);
        return (delta.user + delta.system) / 1000;
      })()
      : performance.now() - wallStart;
    // Measure process CPU time when available so parallel CI worker preemption does not flake,
    // while still catching any catastrophic backtracking well under 250ms for 2,200 classifications.
    expect(elapsedMs).toBeLessThan(250);
  });

  it('classifies refined plain-text subtypes (markdown, table, ip, id, number, filePath, curl, imageData) and rejects removed heuristic noise', () => {
    for (const md of [
      '# Release Notes\n\n- Added **smart icons**\n- Improved [docs](https://example.com)',
      '## Overview\n\n| Key | Value |\n| --- | --- |\n| mode | fast |',
      '```ts\nexport const ok = true;\n```',
      '## Release Notes\n\n- **Bold** only without link or fence or GFM table',
      '# Nami\n\n基于 Tauri 2 与 `src-tauri/src/`。\n\n## 产品与平台边界\n\n- **翻译隐私与无历史**：仅驻留内存。\n\n## 工程约束\n\n1. **计划与确认**：先分析再修改。',
      '## API\n\nUse `parseSmartMarkdown` directly.',
      '## Steps\n- First item\n- Second item',
    ]) {
      expect(recognizeClipboardText(md).match.kind, md).toBe('markdown');
    }
    const truncatedAgentsSummary = '# Nami\n\n基于 Tauri 2 与 `src-tauri/src/`。\n\n## 产品与平台边界\n\n- **翻译隐私与无历史**：结果仅驻留内存。\n'.slice(0, 256);
    expect(recognizeClipboardText(truncatedAgentsSummary, true).match.kind).toBe('markdown');
    expect(recognizeClipboardText('```ts\nconst long = "truncated', true).match.kind).toBe('markdown');
    for (const nonMd of [
      '# Server config\nports:\n  - 8080\n  - 8443',
      '# Heading\n- Item A\n- Item B',
      '## Server config\nports:\n  - 8080\n  - 8443',
      '## Deploy\nREV=`git rev-parse --short HEAD`\necho "$REV"',
      '## Formula\nx = a ** 2 + b ** 2',
      '## Dispatch\nfoo(**kwargs, **other)',
      '## Dispatch\ndict(**a,**b)',
      '## Section Title\nJust plain prose without formatting.',
      '## ---\n- item 1\n- item 2',
      '## Note\n- only one item',
      '## Note\n- - -\n* * *',
    ]) {
      expect(recognizeClipboardText(nonMd).match.kind, `nonMd:${nonMd}`).not.toBe('markdown');
    }

    for (const table of [
      'Name\tRole\tCity\nAlice\tEngineer\tShanghai\nBob\tDesigner\tTokyo',
      'Name\tPhone\tCity\tNote\nAlice\t13800138000\tTokyo\tVIP\n\t13900139000\tOsaka\t',
      '\tPhone\tCity\nAlice\t13800138000\tTokyo\nBob\t13900139000\tOsaka',
      'type\tname\tprice\nPro\tPlan A\t29',
      'select\titem\tfrom\tqty\n1\tBook\tCN\t2',
      'sudo\tgit status\tok\nuser\tgit diff\twarn',
      '$\tgit status\t100\n$\techo hi\t0',
      'docker compose\tup\tprod\ndocker compose\tps\tprod',
    ]) {
      expect(recognizeClipboardText(table).match.kind, table).toBe('table');
    }
    for (const nonTable of [
      'name,role,city\nAlice,Engineer,Shanghai\nBob,Designer,Tokyo',
      'Hi Alice,\nThanks for your help,\nBest regards,',
      '101\tAlice\tActive',
      `Alpha\t${'x'.repeat(245)}\tGamma`,
    ]) {
      expect(recognizeClipboardText(nonTable).match.kind, `nonTable:${nonTable}`).not.toBe('table');
    }
    expect(
      recognizeClipboardText(`ColA\t${'x'.repeat(80)}\nRow1\t${'y'.repeat(80)}\nRow2\t${'z'.repeat(80)}`, true).match.kind,
      'truncated 3-row wide tsv',
    ).toBe('table');

    // Removed math/unit/decoded/area-code heuristics stay plain text.
    for (const plainItem of [
      '2 * 3 * 4',
      '(128 + 256) * 2',
      '7B',
      '8B',
      '16g',
      '5g',
      '536870912 B',
      'PT1H30M',
      'p2d',
      'P3D',
      '72 °F',
      '12/25',
      '2026/12',
      '3/4',
      '2025-2026',
      '8080-8090',
      '0755',
      '0571',
      'SGVsbG8sIE5hbWkh',
      '\\u4f60\\u597d\\u4e16\\u754c',
      '&lt;div&gt;hello&lt;/div&gt;',
      'hello%20world%21',
      '507123456789012345678901',
      '65f1a2b3c4d5e6f7a8b9c0d1',
      '4000123456789012',
      '10 12 15 may 1',
    ]) {
      expect(recognizeClipboardText(plainItem).match.kind, `plain:${plainItem}`).toBe('plain');
    }
    expect(recognizeClipboardText('chmod 755 deploy.sh').match.kind).toBe('terminal');

    for (const ip of [
      '192.168.1.1',
      '8.8.8.8',
      '10.0.0.0/24',
      '172.16.0.0/12',
      '::1',
      'fe80::1',
      '2001:db8::/32',
    ]) {
      expect(recognizeClipboardText(ip).match.kind, ip).toBe('ip');
    }

    for (const id of [
      '550e8400-e29b-41d4-a716-446655440000',
      'urn:uuid:0193a8b2-c4d5-7e6f-8a9b-0c1d2e3f4a5b',
      '01ARZ3NDEKTSV4RRFFQ69G5FAV',
      'ObjectId("65f1a2b3c4d5e6f7a8b9c0d1")',
    ]) {
      expect(recognizeClipboardText(id).match.kind, id).toBe('id');
    }

    for (const num of [
      '0xFF',
      '0x1A_2B',
      '0b1010_0101',
      '0o755',
    ]) {
      expect(recognizeClipboardText(num).match.kind, num).toBe('number');
    }

    const macPaths = [
      '/Applications/Nami.app',
      '/Library/Application Support/dev.local.nami/nami.sqlite3',
      '/System/Library/CoreServices',
      '/Users/demo/My File.png',
      '/Volumes/Backup/data.zip',
      '/private/var/folders/x/y',
      '/tmp',
      '/tmp/',
      '/opt/homebrew/bin',
      '/usr/local/bin/nami',
      '~/Desktop',
      '~/Documents/notes.md',
    ];
    const winPaths = [
      '~\\Pictures\\shot.png',
      'C:\\Users\\demo\\file.txt',
      'D:/Exports/banner.png',
      '"C:\\Users\\demo\\My File.txt"',
      '\\\\?\\C:\\Users\\demo\\file.txt',
    ];
    for (const fp of [...macPaths, ...winPaths]) {
      expect(recognizeClipboardText(fp).match.kind, fp).toBe('filePath');
      expect(mayHaveTextOpenTarget(fp), fp).toBe(true);
    }
    for (const fp of macPaths) {
      expect(recognizeClipboardText(fp, false, { platform: 'macos' }).match.kind, `macOS:${fp}`).toBe('filePath');
      expect(mayHaveTextOpenTarget(fp, 'macos'), `macOS:${fp}`).toBe(true);
    }
    for (const winFp of winPaths) {
      expect(recognizeClipboardText(winFp, false, { platform: 'macos' }).match.kind, `macOS rejects Win:${winFp}`).not.toBe('filePath');
      expect(mayHaveTextOpenTarget(winFp, 'macos'), `macOS rejects Win:${winFp}`).toBe(false);
      expect(recognizeClipboardText(winFp, false, { platform: 'windows' }).match.kind, `Windows:${winFp}`).toBe('filePath');
      expect(mayHaveTextOpenTarget(winFp, 'windows'), `Windows:${winFp}`).toBe(true);
    }
    expect(recognizeClipboardText('~/Desktop', false, { platform: 'windows' }).match.kind).toBe('filePath');
    expect(mayHaveTextOpenTarget('~/Desktop', 'windows')).toBe(true);
    for (const posixFp of macPaths.filter((p) => p.startsWith('/'))) {
      expect(recognizeClipboardText(posixFp, false, { platform: 'windows' }).match.kind, `Windows rejects POSIX:${posixFp}`).not.toBe('filePath');
      expect(mayHaveTextOpenTarget(posixFp, 'windows'), `Windows rejects POSIX:${posixFp}`).toBe(false);
    }
    for (const notFp of [
      '//example.com/path',
      '/dev/null',
      '/learn',
      '/compact',
      '/help',
      '/commit fix bug',
      '/plan fix/bug',
      '/api/v1/users',
      '/v1/clipboard/sync',
      '/users/123',
      '/Users apple',
      '/tmp foo',
      '/tmp/[a-z]+/gi',
      '/',
      '~',
      '\\\\server\\share\\doc.pdf',
      'C:\\Temp\\NUL.png',
      'C:\\Temp\\a.txt:Zone.Identifier',
      '/^[a-z]+$/gi',
      'file:///tmp/test.txt',
    ]) {
      expect(recognizeClipboardText(notFp).match.kind, notFp).not.toBe('filePath');
      expect(mayHaveTextOpenTarget(notFp), notFp).toBe(false);
    }

    for (const curl of [
      'curl -X POST https://api.example.test/v1/orders -H "Content-Type: application/json" -d \'{"id":1}\'',
      '$ curl https://api.example.test/v1/search?q=nami',
      'sudo curl -X POST https://api.example.test/v1/orders -H "Content-Type: application/json"',
      'curl -I https://api.example.test/health',
    ]) {
      expect(recognizeClipboardText(curl).match.kind, curl).toBe('curl');
    }
    expect(recognizeClipboardText('curl -s https://example.com/my%20file.zip').match.kind).toBe('terminal');
    expect(
      recognizeClipboardText('curl -X POST https://api.example.test/v1/orders -H "Authorization: Bearer ', true).match.kind,
      'truncated curl',
    ).toBe('curl');

    for (const img of [
      '<svg viewBox="0 0 24 24"><path d="M0 0h24v24H0z"/></svg>',
      '<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"></svg>',
      'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
      'data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg"></svg>',
    ]) {
      expect(recognizeClipboardText(img).match.kind, img).toBe('imageData');
    }
    expect(recognizeClipboardText('<svg></svg> foo <svg></svg>').match.kind).toBe('code');
    expect(recognizeClipboardText('<!-- header --><root><item>1</item></root>').match.kind).toBe('code');
    expect(recognizeClipboardText('<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist><dict/></plist>').match.kind).toBe('code');
    expect(
      recognizeClipboardText('data:image/png;base64,iVBORw0KGgoAAAANSUhEUg', true).match.kind,
      'truncated image data uri',
    ).toBe('imageData');
    expect(
      recognizeClipboardText('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0', true).match.kind,
      'truncated inline svg',
    ).toBe('imageData');
  });

  it('treats FTP and FTPS addresses as translatable text without link actions', () => {
    for (const text of [
      'ftp://ftp.example.com/pub',
      'ftps://files.example.org/backup/2026.tar.gz',
      'FTP://192.168.1.10:2121/share',
      'ftps://[::1]:990/docs',
      'ftp://localhost/pub',
      'ftp://nas:21/media',
      'ftp://user:pass@ftp.example.com/pub',
      'ftp:///pub',
      'ftp://12345',
      'ftp://nas',
      'ftp://ftp.example.com/pub extra',
      'ftps://files.example.org/backup?name=value',
    ]) {
      expect(recognizeClipboardText(text).match.kind, text).toBe('plain');
      const detail = analyzeDetailText(text);
      expect(detail.recognized.match.kind, text).toBe('plain');
      expect(detail.smart, text).toBeNull();
      expect(isTranslatableTextKind(detail.recognized.match.kind), text).toBe(true);
      expect(mayHaveTextOpenTarget(text), text).toBe(false);
    }
    const truncated = `ftp://ftp.example.com/archive/${'b'.repeat(230)}(`;
    expect(recognizeClipboardText(truncated, true).match.kind).toBe('plain');
  });

  it('fast-rejects non-target text summaries while never missing openable links, emails, or file paths', () => {
    for (const candidate of [
      'https://example.test/path',
      '  http://localhost:8080  ',
      'www.example.test/abc',
      'mailto:team@example.com',
      'a+b@example.test',
      '/Users/demo/My File.png',
      '~/demo/file.txt',
      'C:\\Users\\demo\\file.txt',
      '\\\\?\\C:\\Users\\demo\\file.txt',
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
      'ftp://ftp.example.com/pub',
      'ftps://files.example.org/backup',
      'github.com/atheboron/nami',
      '4.现有解析器的高频边界补全',
      'www.1.中文',
      'MacBook.Pro',
      'example.test',
      'README.md',
      'react@19.3.1',
      '//example.com/path',
      '\\\\server\\share\\doc.pdf',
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

  it('restricts text translation to plain, markdown, and table', () => {
    const allowed: RecognizedText['kind'][] = ['plain', 'markdown', 'table'];
    const excluded: RecognizedText['kind'][] = [
      'link',
      'email',
      'color',
      'json',
      'code',
      'token',
      'imageData',
      'filePath',
      'time',
      'number',
      'ip',
      'id',
      'terminal',
      'sql',
      'curl',
    ];

    for (const kind of allowed) {
      expect(isTranslatableTextKind(kind), `allowed: ${kind}`).toBe(true);
    }
    for (const kind of excluded) {
      expect(isTranslatableTextKind(kind), `excluded: ${kind}`).toBe(false);
    }
    expect(isTranslatableTextKind(null)).toBe(false);
    expect(isTranslatableTextKind(undefined)).toBe(false);
  });
});

describe('parseSmartColor', () => {
  it.each([
    'rgb(255 0 0 / 0.9996)',
    'rgb(100% 0% 0% / 0.9996)',
    'hsl(0deg 100% 50% / 0.9996)',
    'oklch(0.65 0.15 240deg / 0.9996)',
  ])('preserves near-opaque alpha in CSS, RGB, and HSL for %s', (input) => {
    const color = parseSmartColor(input);
    expect(color).toMatchObject({ cssColor: input, hasAlpha: true });
    expect(color?.rgb).toMatch(/^rgba\(.+, 0\.9996\)$/);
    expect(color?.hsl).toMatch(/^hsla\(.+, 0\.9996\)$/);
  });

  it('preserves a near-opaque alpha percentage', () => {
    expect(parseSmartColor('rgb(255 0 0 / 99.96%)')).toMatchObject({
      cssColor: 'rgb(255 0 0 / 99.96%)',
      hasAlpha: true,
      hex: '#FF0000FF',
      rgb: 'rgba(255, 0, 0, 99.96%)',
      hsl: 'hsla(0, 100%, 50%, 99.96%)',
    });
  });

  it('preserves very small nonzero alpha instead of making it fully transparent', () => {
    expect(parseSmartColor('rgb(255 0 0 / 0.0004)')?.rgb).toBe('rgba(255, 0, 0, 0.0004)');
  });

  it('uses opaque forms for alpha 1', () => {
    expect(parseSmartColor('rgb(255 0 0 / 1)')).toMatchObject({
      cssColor: 'rgb(255 0 0)',
      hasAlpha: false,
      hex: '#FF0000',
      rgb: 'rgb(255, 0, 0)',
      hsl: 'hsl(0, 100%, 50%)',
    });
  });
});
