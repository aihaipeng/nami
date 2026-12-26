import { describe, expect, it } from 'vitest';
import {
  cjkPinyinInitial,
  extractSearchInitials,
  filterAndRankAppCandidates,
  formatCandidateSecondaryId,
  indexAppCandidates,
} from './appFuzzySearch';

describe('appFuzzySearch', () => {
  const sample = indexAppCandidates([
    { bundleId: 'chrome.exe', name: 'Google Chrome' },
    { bundleId: 'code.exe', name: 'Visual Studio Code' },
    { bundleId: 'openai.codex_2p2nqsd0c76g0!app', name: 'ChatGPT' },
    { bundleId: 'idman.exe', name: 'Internet Download Manager' },
    { bundleId: '28017charlesmilette.translucenttb_v826wp6bftszj!translucenttb', name: 'TranslucentTB' },
    { bundleId: 'flclash.exe', name: 'FlClash' },
    { bundleId: 'microsoft.windowsnotepad_8wekyb3d8bbwe!app', name: '记事本' },
    { bundleId: 'microsoft.windowsterminal_8wekyb3d8bbwe!app', name: '终端' },
    { bundleId: 'weixin.exe', name: '微信' },
    { bundleId: 'cloudmusic.exe', name: '网易云音乐' },
    { bundleId: '7zfm.exe', name: '7-Zip File Manager' },
    { bundleId: 'keepassxc.exe', name: 'KeePassXC' },
  ]);

  it('extracts English word/CamelCase initials and CJK pinyin initials', () => {
    expect(extractSearchInitials('Visual Studio Code')).toBe('vsc');
    expect(extractSearchInitials('Internet Download Manager')).toBe('idm');
    expect(extractSearchInitials('TranslucentTB')).toBe('ttb');
    expect(extractSearchInitials('7-Zip File Manager')).toBe('7zfm');
    expect(cjkPinyinInitial('记')).toBe('j');
    expect(extractSearchInitials('记事本')).toBe('jsb');
    expect(extractSearchInitials('终端')).toBe('zd');
    expect(extractSearchInitials('微信')).toBe('wx');
    expect(extractSearchInitials('网易云音乐')).toBe('wyyyl');
  });

  it('formats packaged MSIX secondary IDs cleanly while preserving Win32 exe names', () => {
    expect(formatCandidateSecondaryId('openai.codex_2p2nqsd0c76g0!app')).toBe('openai.codex');
    expect(formatCandidateSecondaryId('code.exe')).toBe('code.exe');
    expect(formatCandidateSecondaryId('odd_short!app')).toBe('odd_short!app');
  });

  it('returns original order on empty query and ranks prefix/word/acronym/subsequence/typo matches accurately', () => {
    expect(filterAndRankAppCandidates(sample, '   ')).toBe(sample);

    // Acronym & initials
    expect(filterAndRankAppCandidates(sample, 'vsc')[0]?.item.name).toBe('Visual Studio Code');
    expect(filterAndRankAppCandidates(sample, 'idm')[0]?.item.name).toBe('Internet Download Manager');
    expect(filterAndRankAppCandidates(sample, 'ttb')[0]?.item.name).toBe('TranslucentTB');

    // CJK pinyin initials
    expect(filterAndRankAppCandidates(sample, 'jsb')[0]?.item.name).toBe('记事本');
    expect(filterAndRankAppCandidates(sample, 'zd')[0]?.item.name).toBe('终端');
    expect(filterAndRankAppCandidates(sample, 'wx')[0]?.item.name).toBe('微信');
    expect(filterAndRankAppCandidates(sample, 'wyyyl')[0]?.item.name).toBe('网易云音乐');

    // Ordered subsequence (English + Chinese)
    expect(filterAndRankAppCandidates(sample, 'cgpt')[0]?.item.name).toBe('ChatGPT');
    expect(filterAndRankAppCandidates(sample, 'vscode')[0]?.item.name).toBe('Visual Studio Code');
    expect(filterAndRankAppCandidates(sample, 'flsh')[0]?.item.name).toBe('FlClash');
    expect(filterAndRankAppCandidates(sample, '记本')[0]?.item.name).toBe('记事本');

    // Multi-token out-of-order search
    expect(filterAndRankAppCandidates(sample, 'code visual')[0]?.item.name).toBe('Visual Studio Code');
    expect(filterAndRankAppCandidates(sample, 'manager zip')[0]?.item.name).toBe('7-Zip File Manager');

    // 1-char typo tolerance (adjacent swap / substitution)
    expect(filterAndRankAppCandidates(sample, 'chorme')[0]?.item.name).toBe('Google Chrome');
    expect(filterAndRankAppCandidates(sample, 'chatpgt')[0]?.item.name).toBe('ChatGPT');
    expect(filterAndRankAppCandidates(sample, 'keepasxc')[0]?.item.name).toBe('KeePassXC');

    // Rejects noisy unrelated queries
    expect(filterAndRankAppCandidates(sample, 'zzzzz')).toHaveLength(0);
  });

  it('matches 512 candidates cleanly within performance budget', () => {
    const large = indexAppCandidates(
      Array.from({ length: 512 }, (_, idx) => ({
        bundleId: `app-${idx}.exe`,
        name: idx === 400 ? 'Visual Studio Code Insiders' : `Desktop Utility Program ${idx}`,
      })),
    );
    const t0 = performance.now();
    const hits = filterAndRankAppCandidates(large, 'vsci');
    const elapsed = performance.now() - t0;
    expect(hits[0]?.item.name).toBe('Visual Studio Code Insiders');
    expect(elapsed).toBeLessThan(25);
  });
});
