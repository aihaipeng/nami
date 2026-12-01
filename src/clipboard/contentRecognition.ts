import {
  parseClipboardColorTrimmed,
  parseClipboardEmailTrimmed,
  parseClipboardLinkTrimmed,
  trimClassifyNoiseBounds,
} from './textClassify';

export type RecognizedText =
  | { kind: 'plain' }
  | { kind: 'color'; cssColor: string; hasAlpha: boolean }
  | { kind: 'link'; prefix: string; host: string; rest: string; canonicalHost: string; httpPreviewable: boolean }
  | { kind: 'email'; prefix: string; local: string; domain: string }
  | { kind: 'code' };

export interface TextRecognitionResult {
  leading: string;
  trimmed: string;
  trailing: string;
  match: RecognizedText;
}

const CLI_PATTERNS = [
  /^#!/,
  /^(?:\$\s+)?(?:sudo\s+)?git\s+(?:add|bisect|branch|checkout|cherry-pick|clean|clone|commit|config|diff|fetch|grep|init|log|merge|mv|pull|push|rebase|reflog|remote|reset|restore|revert|rm|show|stash|status|submodule|switch|tag|worktree)\b/,
  /^(?:\$\s+)?(?:sudo\s+)?(?:npm|pnpm|yarn|bun)\s+(?:add|audit|build|ci|create|dev|dlx|exec|i|init|install|link|ls|outdated|pack|publish|remove|rm|run|start|test|uninstall|update|upgrade|why)\b/,
  /^(?:\$\s+)?(?:sudo\s+)?npx\s+\S+/,
  /^(?:\$\s+)?(?:sudo\s+)?cargo\s+(?:add|bench|build|check|clean|clippy|doc|fetch|fix|fmt|init|install|metadata|new|publish|remove|run|test|tree|update)\b/,
  /^(?:\$\s+)?(?:sudo\s+)?docker(?:\s+compose)?\s+(?:attach|build|compose|cp|create|down|exec|images|inspect|kill|logs|network|ps|pull|push|restart|rm|rmi|run|start|stats|stop|system|tag|up|volume)\b/,
  /^(?:\$\s+)?(?:sudo\s+)?(?:kubectl|helm|brew|curl|wget|ssh|scp|rsync|chmod|chown|sqlite3|psql|mysql|redis-cli|ffmpeg|xcodebuild|rustup|rustc|rg|grep|sed|awk|tar|terraform|gh|pytest|uv|pip3?|python3?)\s+(?:-[A-Za-z0-9]|--[A-Za-z0-9]|\S*[/@=.~:+])/,
  /^(?:\$\s+)?(?:sudo\s+)?(?:brew|kubectl|helm|gh|terraform|rustup)\s+(?:apply|auth|create|delete|describe|destroy|edit|exec|fmt|get|info|init|install|issue|list|logs|outdated|plan|pr|release|repo|search|show|status|tap|uninstall|update|upgrade|validate|workflow)\b/,
  /^(?:\$\s+)?(?:sudo\s+)?go\s+(?:build|doc|env|fmt|generate|get|install|list|mod|run|test|tool|vet|work)\b/,
  /^(?:\$\s+)?(?:sudo\s+)?(?:find|ls|rm|cp|mv|mkdir|cat|head|tail)\s+(?:-[A-Za-z]+|[./~])/,
];

const SQL_RE = /^(?:SELECT\b[\s\S]+\bFROM\b|INSERT\s+INTO\b|UPDATE\s+\S+\s+SET\b|DELETE\s+FROM\b|CREATE\s+(?:OR\s+REPLACE\s+)?(?:TABLE|INDEX|VIEW|FUNCTION|TRIGGER)\b|ALTER\s+TABLE\b|DROP\s+(?:TABLE|INDEX|VIEW)\b|WITH\s+[A-Za-z_][A-Za-z0-9_]*\s+AS\s*\()/i;

const CODE_START_RE = /^(?:import\s+(?:type\s+)?[\w*{]|export\s+(?:default\s+|const\s+|let\s+|function\s+|async\s+|class\s+|type\s+|interface\s+|enum\s+)|(?:export\s+)?(?:async\s+)?function\s+[A-Za-z_$]|(?:const|let|var)\s+[A-Za-z_${[][\w$,\s{}[\]:]*=\s*\S|(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:fn|struct|enum|trait|impl|mod|type)\s+[A-Za-z_]|use\s+[A-Za-z_][A-Za-z0-9_]*::|def\s+[A-Za-z_]\w*\s*\(|from\s+[A-Za-z_][\w.]*\s+import\s+|func\s+(?:\([^)]+\)\s+)?[A-Za-z_]\w*\s*\(|#include\s+[<"]|package\s+[a-z_][\w.]*\s*;?|@(?:media|keyframes|supports|layer)\s+)/;

const SINGLE_LINE_CSS_RE = /^[.#@:[\w][^{\n]{0,80}\{\s*[a-z-]+\s*:\s*[^;\n]+;?\s*\}$/;
const HTML_START_RE = /^(?:<!DOCTYPE\s+html\b|<!doctype\s+html\b|<\?xml\b|<[A-Za-z][A-Za-z0-9:-]*(?:\s+[^<>]*?)?>)/;

function isJsonText(value: string, sample: string): boolean {
  const first = sample[0];
  if (first !== '{' && first !== '[') return false;
  if (value.length <= 4096) {
    const last = value[value.length - 1];
    if ((first === '{' && last === '}') || (first === '[' && last === ']')) {
      try {
        const parsed: unknown = JSON.parse(value);
        if (Array.isArray(parsed)) {
          return parsed.length >= 2 || (parsed.length === 1 && (typeof parsed[0] === 'object' && parsed[0] !== null || typeof parsed[0] === 'string'));
        }
        return typeof parsed === 'object' && parsed !== null;
      } catch {
        // Fall through to truncated-preview check below when backend summary truncated long JSON.
      }
    }
  }
  return /^\{\s*"[^"\r\n]+"\s*:/.test(sample) || /^\[\s*\{\s*"[^"\r\n]+"\s*:/.test(sample);
}

const COMMENT_LINE_RE = /^(?:\/\/|\/\*|\*\/|\*\s|#!)/;
const CODE_KEYWORD_START_RE = /^(?:if|else|for|while|switch|case|return|try|catch|finally|throw|break|continue|class|struct|enum|trait|impl|match|loop|async|await|const|let|var|function|export|import|pub|fn|def|func|package|using|namespace|type|interface)\b/;
const PROSE_PUNCT_RE = /[。，、；！？（）【】《》—]/;
const QUOTE_RE = /["'`]/;

function isCodeLikeLine(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed) return false;
  if (COMMENT_LINE_RE.test(trimmed)) return true;
  if (PROSE_PUNCT_RE.test(trimmed) && !QUOTE_RE.test(trimmed)) return false;
  if (CODE_KEYWORD_START_RE.test(trimmed)) return true;
  if (/[{};]$/.test(trimmed)) return true;
  if (/\)$/.test(trimmed) && /[A-Za-z0-9_$\]]\([^)]*\)$/.test(trimmed)) return true;
  if (/(?:=>|->|===|!==|\&\&|\|\|)/.test(trimmed)) return true;
  if (/^[A-Za-z_$.[\]0-9]+\s*(?::=|=)\s*\S/.test(trimmed)) return true;
  if (/^(?:  +|\t)\S/.test(line) && (/[{}();=]/.test(trimmed) || /\b[A-Za-z_$]\w*\([^)\n]*\)/.test(trimmed))) return true;
  return false;
}

function isProseLine(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed || /^(?:\/\/|\/\*|\*|#)/.test(trimmed)) return false;
  if (PROSE_PUNCT_RE.test(trimmed) && !QUOTE_RE.test(trimmed)) return true;
  if (/[\u4e00-\u9fff]{4,}/.test(trimmed) && !QUOTE_RE.test(trimmed) && !/[{};=]/.test(trimmed)) return true;
  // Multi-word natural-language sentence or heading without structural code tokens.
  if (/[A-Za-z\u4e00-\u9fff]/.test(trimmed) && !/[{};=<>]|=>|->|::/.test(trimmed)) {
    const words = trimmed.split(/\s+/).filter(Boolean);
    if (words.length >= 4) return true;
  }
  return false;
}

export function isCodeText(value: string): boolean {
  if (value.length < 3) return false;
  const sample = value.length > 2048 ? value.slice(0, 2048) : value;
  if (isJsonText(value, sample)) return true;
  if (HTML_START_RE.test(sample) && (/<\/[A-Za-z]/.test(sample) || /\/>/.test(sample) || /^<!DOCTYPE\b|^<\?xml\b/i.test(sample) || /\s[A-Za-z_:][\w:.-]*\s*=\s*["']/.test(sample))) return true;
  if (CLI_PATTERNS.some((pattern) => pattern.test(sample))) return true;
  if (SQL_RE.test(sample)) return true;
  if (CODE_START_RE.test(sample)) return true;
  if (!sample.includes('\n') && SINGLE_LINE_CSS_RE.test(sample)) return true;

  const lines = sample.split('\n').filter((line) => line.trim().length > 0);
  if (lines.length < 2) return false;

  // Reject prose / Markdown / technical documents that merely embed an inline symbol or code snippet.
  let codeLikeLines = 0;
  let proseLines = 0;
  for (const line of lines) {
    if (isCodeLikeLine(line)) codeLikeLines += 1;
    if (isProseLine(line)) proseLines += 1;
  }
  if (codeLikeLines * 2 < lines.length || proseLines * 4 >= lines.length) {
    return false;
  }

  let signals = 0;
  const indented = lines.filter((line) => /^(?:  +|\t)\S/.test(line)).length;
  if (indented >= 1 && (lines.some((line) => /[{}();]$/.test(line.trim())) || indented >= 2 && lines.some((line) => /:\s*\S/.test(line)))) signals += 1;
  if (lines.some((line) => /\{\s*$/.test(line)) && lines.some((line) => /^\s*\}[;,]?\s*$/.test(line))) signals += 1;
  if (lines.filter((line) => /;\s*$/.test(line)).length >= 2) signals += 1;
  if (/(?:=>|->|::|===|!==|\&\&|\|\|)/.test(sample)) signals += 1;
  if (lines.some((line) => /^\s*(?:\/\/|\/\*|\*\/)/.test(line))) signals += 1;
  if (/\b[A-Za-z_$]\w*\([^)\n]*\)\s*(?:\{|;|\.)/.test(sample)) signals += 1;
  return signals >= 2;
}

export function recognizeClipboardText(raw: string): TextRecognitionResult {
  const { leading, trimmed, trailing } = trimClassifyNoiseBounds(raw);
  if (!trimmed) return { leading, trimmed, trailing, match: { kind: 'plain' } };
  const link = parseClipboardLinkTrimmed(trimmed);
  if (link) {
    return {
      leading,
      trimmed,
      trailing,
      match: {
        kind: 'link',
        prefix: link.prefix,
        host: link.host,
        rest: link.rest,
        canonicalHost: link.canonicalHost,
        httpPreviewable: link.httpPreviewable,
      },
    };
  }
  const email = parseClipboardEmailTrimmed(trimmed);
  if (email) {
    return {
      leading,
      trimmed,
      trailing,
      match: {
        kind: 'email',
        prefix: email.prefix,
        local: email.local,
        domain: email.domain,
      },
    };
  }
  const color = parseClipboardColorTrimmed(trimmed);
  if (color) return { leading, trimmed, trailing, match: color };
  if (isCodeText(trimmed)) return { leading, trimmed, trailing, match: { kind: 'code' } };
  return { leading, trimmed, trailing, match: { kind: 'plain' } };
}
