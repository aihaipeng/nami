const PINYIN_ANCHORS: readonly (readonly [string, string])[] = [
  ['a', '阿'], ['b', '八'], ['c', '擦'], ['d', '搭'], ['e', '蛾'],
  ['f', '发'], ['g', '噶'], ['h', '哈'], ['j', '击'], ['k', '喀'],
  ['l', '垃'], ['m', '妈'], ['n', '拿'], ['o', '哦'], ['p', '啪'],
  ['q', '七'], ['r', '然'], ['s', '撒'], ['t', '塌'], ['w', '挖'],
  ['x', '昔'], ['y', '压'], ['z', '匝'],
];

const MAX_PINYIN_CHAR_CACHE = 2048;
const pinyinCharCache = new Map<string, string>();
let zhCollator: Intl.Collator | null | undefined;

function getZhPinyinCollator(): Intl.Collator | null {
  if (zhCollator !== undefined) return zhCollator;
  try {
    const candidate = new Intl.Collator('zh-CN');
    zhCollator = candidate.compare('阿', '匝') < 0 && candidate.compare('八', '擦') < 0
      ? candidate
      : null;
  } catch {
    zhCollator = null;
  }
  return zhCollator;
}

function isCjkIdeograph(code: number): boolean {
  return code >= 0x4e00 && code <= 0x9fff;
}

function isAsciiAlphaNum(code: number): boolean {
  return (code >= 48 && code <= 57)
    || (code >= 65 && code <= 90)
    || (code >= 97 && code <= 122);
}

function isAsciiUpper(code: number): boolean {
  return code >= 65 && code <= 90;
}

function isAsciiLower(code: number): boolean {
  return code >= 97 && code <= 122;
}

function isSeparatorCode(code: number): boolean {
  return !isAsciiAlphaNum(code) && !isCjkIdeograph(code);
}

export function cjkPinyinInitial(ch: string): string {
  if (ch.length !== 1) return '';
  const code = ch.charCodeAt(0);
  if (!isCjkIdeograph(code)) return '';
  const cached = pinyinCharCache.get(ch);
  if (cached !== undefined) return cached;
  const collator = getZhPinyinCollator();
  if (!collator) return '';
  let lo = 0;
  let hi = PINYIN_ANCHORS.length - 1;
  let result = '';
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (collator.compare(ch, PINYIN_ANCHORS[mid][1]) >= 0) {
      result = PINYIN_ANCHORS[mid][0];
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  if (pinyinCharCache.size >= MAX_PINYIN_CHAR_CACHE) {
    pinyinCharCache.clear();
  }
  pinyinCharCache.set(ch, result);
  return result;
}

export function extractSearchInitials(text: string): string {
  let out = '';
  let prevCode = 0;
  let wordHasLower = false;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (isCjkIdeograph(code)) {
      const py = cjkPinyinInitial(text[i]);
      if (py) out += py;
      wordHasLower = false;
      prevCode = code;
      continue;
    }
    if (isAsciiAlphaNum(code)) {
      const startsWord = i === 0 || isSeparatorCode(prevCode) || isCjkIdeograph(prevCode);
      if (startsWord) wordHasLower = false;
      const camelBoundary = isAsciiUpper(code) && (
        isAsciiLower(prevCode)
        || (isAsciiUpper(prevCode) && (wordHasLower || (i + 1 < text.length && isAsciiLower(text.charCodeAt(i + 1)))))
      );
      if (startsWord || camelBoundary) {
        out += text[i].toLowerCase();
      }
      if (isAsciiLower(code)) wordHasLower = true;
    } else {
      wordHasLower = false;
    }
    prevCode = code;
  }
  return out;
}

export function formatCandidateSecondaryId(bundleId: string): string {
  const bang = bundleId.indexOf('!');
  if (bang <= 0 || bang >= bundleId.length - 1 || bundleId.indexOf('!', bang + 1) !== -1) {
    return bundleId;
  }
  const family = bundleId.slice(0, bang);
  const underscore = family.lastIndexOf('_');
  if (underscore > 0 && /^[A-Za-z0-9]{13}$/.test(family.slice(underscore + 1))) {
    return family.slice(0, underscore);
  }
  return bundleId;
}

function splitWordTokens(text: string): string[] {
  const words: string[] = [];
  let start = -1;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    if (isAsciiAlphaNum(code)) {
      if (start < 0) start = i;
    } else if (start >= 0) {
      words.push(text.slice(start, i));
      start = -1;
    }
  }
  if (start >= 0) words.push(text.slice(start));
  return words;
}

function stripExeExtension(id: string): string {
  return id.endsWith('.exe') ? id.slice(0, -4) : id;
}

export interface IndexedAppCandidate<T extends { bundleId: string; name: string }> {
  item: T;
  index: number;
  nameLower: string;
  bundleIdLower: string;
  secondaryId: string;
  secondaryIdLower: string;
  initials: string;
  words: string[];
}

export function indexAppCandidates<T extends { bundleId: string; name: string }>(
  items: readonly T[],
): IndexedAppCandidate<T>[] {
  return items.map((item, index) => {
    const nameLower = item.name.toLowerCase();
    const bundleIdLower = item.bundleId.toLowerCase();
    const secondaryId = formatCandidateSecondaryId(item.bundleId);
    const secondaryIdLower = secondaryId.toLowerCase();
    const initials = extractSearchInitials(item.name);
    const idStem = stripExeExtension(secondaryIdLower);
    const words = splitWordTokens(`${nameLower} ${idStem}`);
    return {
      item,
      index,
      nameLower,
      bundleIdLower,
      secondaryId,
      secondaryIdLower,
      initials,
      words,
    };
  });
}

function isWordBoundary(target: string, pos: number): boolean {
  if (pos <= 0) return true;
  return isSeparatorCode(target.charCodeAt(pos - 1));
}

function scoreSubsequence(query: string, target: string): number {
  const qLen = query.length;
  const tLen = target.length;
  if (qLen < 2 || qLen > tLen) return 0;

  let qi = 0;
  let first = -1;
  let last = -1;
  let consecutive = 0;
  let maxConsecutive = 0;
  let boundaryHits = 0;
  let gaps = 0;

  for (let ti = 0; ti < tLen && qi < qLen; ti += 1) {
    if (target.charCodeAt(ti) !== query.charCodeAt(qi)) continue;
    if (first < 0) {
      first = ti;
    } else if (ti === last + 1) {
      consecutive += 1;
      if (consecutive > maxConsecutive) maxConsecutive = consecutive;
    } else {
      gaps += ti - last - 1;
      consecutive = 0;
    }
    if (isWordBoundary(target, ti)) boundaryHits += 1;
    last = ti;
    qi += 1;
  }

  if (qi < qLen) return 0;

  const span = last - first + 1;
  const strongStructure = boundaryHits >= 2 || maxConsecutive >= Math.max(2, Math.floor(qLen / 2));
  if (span > qLen * 3 + 2 && !strongStructure) {
    return 0;
  }

  return Math.max(
    360,
    460 + maxConsecutive * 16 + boundaryHits * 18 - gaps * 3 - Math.min(first, 20),
  );
}

function isWithinOneEdit(a: string, b: string): boolean {
  const la = a.length;
  const lb = b.length;
  if (Math.abs(la - lb) > 1) return false;
  if (la === lb) {
    let diff = -1;
    for (let i = 0; i < la; i += 1) {
      if (a.charCodeAt(i) !== b.charCodeAt(i)) {
        if (diff < 0) {
          diff = i;
        } else {
          // Allow one adjacent transposition (e.g. "chorme" <-> "chrome").
          if (i === diff + 1
            && a.charCodeAt(diff) === b.charCodeAt(i)
            && a.charCodeAt(i) === b.charCodeAt(diff)) {
            for (let j = i + 1; j < la; j += 1) {
              if (a.charCodeAt(j) !== b.charCodeAt(j)) return false;
            }
            return true;
          }
          return false;
        }
      }
    }
    return diff >= 0;
  }
  const shorter = la < lb ? a : b;
  const longer = la < lb ? b : a;
  let si = 0;
  let li = 0;
  let skipped = false;
  while (si < shorter.length && li < longer.length) {
    if (shorter.charCodeAt(si) === longer.charCodeAt(li)) {
      si += 1;
      li += 1;
    } else {
      if (skipped) return false;
      skipped = true;
      li += 1;
    }
  }
  return true;
}

function isPureAsciiAlphaNum(token: string): boolean {
  for (let i = 0; i < token.length; i += 1) {
    if (!isAsciiAlphaNum(token.charCodeAt(i))) return false;
  }
  return token.length > 0;
}

function scoreSingleToken(token: string, entry: IndexedAppCandidate<{ bundleId: string; name: string }>): number {
  const { nameLower, secondaryIdLower, bundleIdLower, initials, words } = entry;
  const lenPenalty = Math.min(40, nameLower.length);

  // Tier 1: exact match
  if (nameLower === token || secondaryIdLower === token || stripExeExtension(secondaryIdLower) === token) {
    return 1000;
  }

  // Tier 2: prefix match
  if (nameLower.startsWith(token)) return 940 - lenPenalty;
  if (secondaryIdLower.startsWith(token)) return 900 - lenPenalty;
  if (bundleIdLower.startsWith(token)) return 880 - lenPenalty;

  // Tier 3: word-boundary substring or acronym/pinyin initials match
  const nameIdx = nameLower.indexOf(token);
  if (nameIdx > 0 && isWordBoundary(nameLower, nameIdx)) {
    return 830 - Math.min(30, nameIdx) - Math.min(20, nameLower.length);
  }
  if (initials.length > 0) {
    if (initials === token) return 820 - Math.min(20, nameLower.length);
    if (initials.startsWith(token)) return 780 - Math.min(20, initials.length);
  }

  // Tier 4: contiguous substring match
  if (nameIdx >= 0) return 680 - Math.min(30, nameIdx);
  const secIdx = secondaryIdLower.indexOf(token);
  if (secIdx >= 0) return 640 - Math.min(30, secIdx);
  const idIdx = bundleIdLower.indexOf(token);
  if (idIdx >= 0) return 610 - Math.min(30, idIdx);
  if (token.length >= 2 && initials.includes(token)) return 590;

  // Tier 5: ordered subsequence fuzzy match
  const subBest = Math.max(
    scoreSubsequence(token, nameLower),
    scoreSubsequence(token, secondaryIdLower) - 20,
    token.length >= 2 ? scoreSubsequence(token, initials) - 30 : 0,
  );
  if (subBest > 0) return subBest;

  // Tier 6: 1-character typo tolerance for longer ASCII queries (e.g. "chorme", "chatpgt")
  if (token.length >= 4 && isPureAsciiAlphaNum(token)) {
    for (const word of words) {
      if (word.length < 3) continue;
      if (isWithinOneEdit(token, word)) return 320 - Math.min(20, word.length);
      if (word.length > token.length && isWithinOneEdit(token, word.slice(0, token.length))) {
        return 290 - Math.min(20, word.length);
      }
    }
  }

  return 0;
}

export function filterAndRankAppCandidates<T extends { bundleId: string; name: string }>(
  indexed: readonly IndexedAppCandidate<T>[],
  rawQuery: string,
): IndexedAppCandidate<T>[] {
  const normalized = rawQuery.trim().toLowerCase();
  if (!normalized) return indexed as IndexedAppCandidate<T>[];

  const tokens = normalized.split(/\s+/).filter(Boolean);
  const scored: { entry: IndexedAppCandidate<T>; score: number }[] = [];

  for (let i = 0; i < indexed.length; i += 1) {
    const entry = indexed[i];
    if (tokens.length === 1) {
      const score = scoreSingleToken(tokens[0], entry);
      if (score > 0) scored.push({ entry, score });
      continue;
    }
    let total = 0;
    let matchedAll = true;
    for (let t = 0; t < tokens.length; t += 1) {
      const partScore = scoreSingleToken(tokens[t], entry);
      if (partScore <= 0) {
        matchedAll = false;
        break;
      }
      total += partScore;
    }
    if (matchedAll) {
      scored.push({ entry, score: Math.round(total / tokens.length) });
    }
  }

  scored.sort((a, b) => b.score - a.score || a.entry.index - b.entry.index);
  return scored.map((item) => item.entry);
}
