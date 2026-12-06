export type InvisibleToken =
  | { kind: 'text'; text: string }
  | { kind: 'space'; text: ' ' }
  | { kind: 'tab'; text: '\t' }
  | { kind: 'newline'; text: '\r\n' | '\n' | '\r' };

export function tokenizeInvisibleCharacters(text: string): InvisibleToken[] {
  const len = text.length;
  if (len === 0) return [];

  const tokens: InvisibleToken[] = [];
  let pos = 0;

  const pushText = (chunk: string) => {
    if (!chunk) return;
    const prev = tokens[tokens.length - 1];
    if (prev && prev.kind === 'text') {
      prev.text += chunk;
    } else {
      tokens.push({ kind: 'text', text: chunk });
    }
  };

  while (pos < len) {
    let lineEnd = pos;
    while (lineEnd < len) {
      const code = text.charCodeAt(lineEnd);
      if (code === 0x0a || code === 0x0d) break;
      lineEnd += 1;
    }

    const lineStart = pos;
    let cursor = lineStart;
    let textStart = -1;

    while (cursor < lineEnd) {
      const code = text.charCodeAt(cursor);
      if (code === 0x09) {
        if (textStart !== -1) {
          pushText(text.slice(textStart, cursor));
          textStart = -1;
        }
        tokens.push({ kind: 'tab', text: '\t' });
        cursor += 1;
        continue;
      }

      if (code === 0x20) {
        const runStart = cursor;
        while (cursor < lineEnd && text.charCodeAt(cursor) === 0x20) {
          cursor += 1;
        }
        const runLen = cursor - runStart;
        const isEdge = runStart === lineStart || cursor === lineEnd;

        if (!isEdge && runLen === 1) {
          if (textStart === -1) textStart = runStart;
          continue;
        }

        const flushStart = textStart !== -1 ? textStart : runStart;
        const flushEnd = isEdge ? runStart : runStart + 1;
        if (flushStart < flushEnd) {
          pushText(text.slice(flushStart, flushEnd));
        }
        textStart = -1;

        const markedSpaces = isEdge ? runLen : runLen - 1;
        for (let s = 0; s < markedSpaces; s += 1) {
          tokens.push({ kind: 'space', text: ' ' });
        }
        continue;
      }

      if (textStart === -1) textStart = cursor;
      cursor += 1;
    }

    if (textStart !== -1) {
      pushText(text.slice(textStart, lineEnd));
    }

    if (lineEnd < len) {
      const br = text.charCodeAt(lineEnd);
      if (br === 0x0d && lineEnd + 1 < len && text.charCodeAt(lineEnd + 1) === 0x0a) {
        tokens.push({ kind: 'newline', text: '\r\n' });
        pos = lineEnd + 2;
      } else if (br === 0x0d) {
        tokens.push({ kind: 'newline', text: '\r' });
        pos = lineEnd + 1;
      } else {
        tokens.push({ kind: 'newline', text: '\n' });
        pos = lineEnd + 1;
      }
    } else {
      pos = lineEnd;
    }
  }

  return tokens;
}
