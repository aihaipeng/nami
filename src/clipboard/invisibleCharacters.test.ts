import { describe, expect, it } from 'vitest';
import { MAX_INVISIBLE_MARKERS, tokenizeInvisibleCharacters } from './invisibleCharacters';

describe('tokenizeInvisibleCharacters', () => {
  it('returns an empty array for an empty string', () => {
    expect(tokenizeInvisibleCharacters('')).toEqual([]);
  });

  it('omits dots for single inter-word spaces while keeping exact text reconstruction', () => {
    const input = 'hello world again';
    const tokens = tokenizeInvisibleCharacters(input);
    expect(tokens).toEqual([{ kind: 'text', text: 'hello world again' }]);
    expect(tokens.map((t) => t.text).join('')).toBe(input);
  });

  it('marks leading spaces, trailing spaces, and consecutive extra interior spaces', () => {
    const input = '  foo  bar   baz  ';
    const tokens = tokenizeInvisibleCharacters(input);
    expect(tokens).toEqual([
      { kind: 'space', text: ' ' },
      { kind: 'space', text: ' ' },
      { kind: 'text', text: 'foo ' },
      { kind: 'space', text: ' ' },
      { kind: 'text', text: 'bar ' },
      { kind: 'space', text: ' ' },
      { kind: 'space', text: ' ' },
      { kind: 'text', text: 'baz' },
      { kind: 'space', text: ' ' },
      { kind: 'space', text: ' ' },
    ]);
    expect(tokens.map((t) => t.text).join('')).toBe(input);
  });

  it('marks all spaces on whitespace-only lines', () => {
    const input = ' \n   \r\n  ';
    const tokens = tokenizeInvisibleCharacters(input);
    expect(tokens).toEqual([
      { kind: 'space', text: ' ' },
      { kind: 'newline', text: '\n' },
      { kind: 'space', text: ' ' },
      { kind: 'space', text: ' ' },
      { kind: 'space', text: ' ' },
      { kind: 'newline', text: '\r\n' },
      { kind: 'space', text: ' ' },
      { kind: 'space', text: ' ' },
    ]);
    expect(tokens.map((t) => t.text).join('')).toBe(input);
  });

  it('tokenizes tabs and CRLF, LF, and standalone CR line breaks losslessly', () => {
    const input = '\tindented\tcolumn\r\nnext\nlast\r';
    const tokens = tokenizeInvisibleCharacters(input);
    expect(tokens).toEqual([
      { kind: 'tab', text: '\t' },
      { kind: 'text', text: 'indented' },
      { kind: 'tab', text: '\t' },
      { kind: 'text', text: 'column' },
      { kind: 'newline', text: '\r\n' },
      { kind: 'text', text: 'next' },
      { kind: 'newline', text: '\n' },
      { kind: 'text', text: 'last' },
      { kind: 'newline', text: '\r' },
    ]);
    expect(tokens.map((t) => t.text).join('')).toBe(input);
  });

  it('preserves astral Unicode characters across space runs', () => {
    const input = '😀  🚀 a b';
    const tokens = tokenizeInvisibleCharacters(input);
    expect(tokens).toEqual([
      { kind: 'text', text: '😀 ' },
      { kind: 'space', text: ' ' },
      { kind: 'text', text: '🚀 a b' },
    ]);
    expect(tokens.map((t) => t.text).join('')).toBe(input);
  });

  it('caps emitted marker tokens at maxMarkers while reconstructing the exact original text', () => {
    expect(MAX_INVISIBLE_MARKERS).toBe(4_000);

    const mixed = '  alpha\t\tbeta   gamma\n\t  delta\r\n  epsilon';
    for (const limit of [0, 1, 3, 5, 8]) {
      const tokens = tokenizeInvisibleCharacters(mixed, limit);
      const markerCount = tokens.filter((t) => t.kind !== 'text').length;
      expect(markerCount).toBeLessThanOrEqual(limit);
      expect(tokens.map((t) => t.text).join('')).toBe(mixed);
    }

    const huge = `${'  a\tb\n'.repeat(2_000)}`;
    const cappedTokens = tokenizeInvisibleCharacters(huge, MAX_INVISIBLE_MARKERS);
    const cappedMarkers = cappedTokens.filter((t) => t.kind !== 'text').length;
    expect(cappedMarkers).toBe(MAX_INVISIBLE_MARKERS);
    expect(cappedTokens.map((t) => t.text).join('')).toBe(huge);
  });
});
