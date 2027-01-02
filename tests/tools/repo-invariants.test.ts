/** Executable repository invariants replacing prose rules. */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

const LAYOUT_KEYFRAME_PROPERTIES = [
  'width', 'height', 'min-width', 'max-width', 'min-height', 'max-height',
  'top', 'right', 'bottom', 'left', 'margin', 'margin-top', 'margin-right',
  'margin-bottom', 'margin-left', 'padding', 'padding-top', 'padding-right',
  'padding-bottom', 'padding-left', 'border-width',
];

function walkFiles(dir: string): string[] {
  if (!fs.existsSync(dir)) return [];
  const results: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      results.push(...walkFiles(full));
    } else if (entry.isFile()) {
      results.push(full);
    }
  }
  return results.sort();
}

function iterNonTestFrontendFiles(...suffixes: string[]): string[] {
  return walkFiles(path.join(ROOT, 'src')).filter((file) => {
    if (!suffixes.some((ext) => file.endsWith(ext))) return false;
    if (file.endsWith('.test.ts') || file.endsWith('.test.tsx')) return false;
    return true;
  });
}

function stripRustTestSections(source: string): string {
  const lines = source.split(/\r?\n/);
  const out: string[] = [];
  let skipDepth: number | null = null;
  let sawCfgTest = false;
  for (const line of lines) {
    const stripped = line.trim();
    if (skipDepth !== null) {
      skipDepth += (line.match(/\{/g)?.length ?? 0) - (line.match(/\}/g)?.length ?? 0);
      if (skipDepth <= 0) skipDepth = null;
      continue;
    }
    if (stripped === '#[cfg(test)]') {
      sawCfgTest = true;
      continue;
    }
    if (sawCfgTest) {
      sawCfgTest = false;
      if (line.includes('{')) {
        skipDepth = (line.match(/\{/g)?.length ?? 0) - (line.match(/\}/g)?.length ?? 0);
        if (skipDepth <= 0) skipDepth = null;
        continue;
      }
    }
    out.push(line);
  }
  return out.join('\n');
}

function extractKeyframesBlocks(cssText: string): Array<[string, string]> {
  const blocks: Array<[string, string]> = [];
  const re = /@keyframes\s+([A-Za-z0-9_-]+)\s*\{/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(cssText)) !== null) {
    const start = match.index + match[0].length;
    let depth = 1;
    let idx = start;
    while (idx < cssText.length && depth > 0) {
      if (cssText[idx] === '{') depth += 1;
      else if (cssText[idx] === '}') depth -= 1;
      idx += 1;
    }
    blocks.push([match[1], cssText.slice(start, idx - 1)]);
  }
  return blocks;
}

function trackedRootMarkdowns(): string[] {
  const result = spawnSync('git', ['ls-files', '--', ':(top)*.md'], {
    cwd: ROOT,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (!result.error && result.status === 0) {
    // Git's `:(top)*.md` pathspec matches `/` across subdirectories; filter to root-level files only.
    return result.stdout
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => Boolean(line) && !line.includes('/'))
      .sort();
  }
  return fs
    .readdirSync(ROOT)
    .filter((name) => name.endsWith('.md') && name !== 'AGENTS.md' && name !== 'CLAUDE.md')
    .sort();
}

function extractRustTestFns(source: string): Array<[string, string]> {
  const fns: Array<[string, string]> = [];
  const re = /#\[test\](?:\s*#\[[^\]]+\])*\s*(?:async\s+)?fn\s+([A-Za-z0-9_]+)\s*\([^)]*\)[^{]*\{/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(source)) !== null) {
    const start = match.index + match[0].length;
    let depth = 1;
    let idx = start;
    while (idx < source.length && depth > 0) {
      if (source[idx] === '{') depth += 1;
      else if (source[idx] === '}') depth -= 1;
      idx += 1;
    }
    fns.push([match[1], source.slice(start, idx - 1)]);
  }
  return fns;
}

function findHardcodedMachinePathFsCalls(text: string): string[] {
  const pattern =
    /\b(?:readFileSync|writeFileSync|readFile|writeFile|existsSync|statSync|readdirSync|openSync)\s*\(\s*['"`](?:\/Users\/|\/home\/|[A-Za-z]:[/\\]Users[/\\])/;
  return text
    .split(/\r?\n/)
    .map((line, i) => (pattern.test(line) ? `line ${i + 1}: ${line.trim()}` : null))
    .filter((hit): hit is string => hit !== null);
}

function findUnencodedNodeTextIo(text: string): string[] {
  const violations: string[] = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/\bwriteFileSync\s*\([^,]+,\s*(?:['"`]|JSON\.stringify\()/.test(line) && !/utf-?8/i.test(line)) {
      violations.push(`line ${i + 1}: writeFileSync missing explicit 'utf8' encoding`);
    }
  }
  return violations;
}

function findRustTestPortabilityViolations(text: string): string[] {
  const violations: string[] = [];
  const posixFileLiteral = /["'](?:\/tmp\/|\/synthetic\/)/;
  const fileApi = /clipboard_insert|clipboard_set_directory_paths|ClipboardFileRepresentation/;
  for (const [fnName, body] of extractRustTestFns(text)) {
    if (body.includes('kind') && body.includes('"files"') && fileApi.test(body) && !body.includes('INSERT INTO')) {
      if (posixFileLiteral.test(body)) {
        violations.push(`${fnName}: hardcoded POSIX path in files-kind test record`);
      }
    }
    const opensDiskDb = body.includes('HistoryDatabase::open(') && !body.includes('Path::new(":memory:")');
    const removeMatch = /\bremove_dir_all\([^)]*\)\s*\.unwrap\(\)/.exec(body);
    if (opensDiskDb && removeMatch) {
      const beforeRemove = body.slice(0, removeMatch.index);
      const hasDrop = beforeRemove.includes('drop(');
      const lastOpen = beforeRemove.lastIndexOf('HistoryDatabase::open(');
      const afterLastOpen = beforeRemove.slice(lastOpen);
      const openBraces = (afterLastOpen.match(/\{/g)?.length ?? 0);
      const closeBraces = (afterLastOpen.match(/\}/g)?.length ?? 0);
      if (!hasDrop && closeBraces <= openBraces) {
        violations.push(`${fnName}: remove_dir_all().unwrap() without dropping file-backed HistoryDatabase first`);
      }
    }
  }
  return violations;
}

function findRustMockServerDeadlockRisks(text: string): string[] {
  const violations: string[] = [];
  for (const [fnName, body] of extractRustTestFns(text)) {
    if (!body.includes('listener.accept()') || !body.includes('thread::sleep') || !body.includes('server.join()')) {
      continue;
    }
    if (/for\s+_\s+in\s+0\.\.\d+/.test(body) && !body.includes('break') && !body.includes('set_nonblocking')) {
      violations.push(`${fnName}: fixed-count listener.accept() loop with thread::sleep can deadlock on timeout`);
    }
  }
  return violations;
}

function escapeRegExp(str: string): string {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

describe('repository invariants', () => {
  it('no banned floating feedback UI', () => {
    const bannedPatterns = [
      /\bRecordFeedback\b/,
      /record-feedback/,
      /Content copied\. Press/,
      /内容已复制，请使用/,
      /The original file was moved or deleted/,
    ];
    const violations: string[] = [];
    for (const file of iterNonTestFrontendFiles('.ts', '.tsx', '.css')) {
      const text = fs.readFileSync(file, 'utf8');
      for (const pattern of bannedPatterns) {
        if (pattern.test(text)) {
          violations.push(`${path.relative(ROOT, file)}: matches ${pattern}`);
        }
      }
    }
    expect(violations, `Banned floating feedback UI/copy found:\n${violations.join('\n')}`).toEqual([]);
  });

  it('CSS animation performance invariants', () => {
    const violations: string[] = [];
    for (const file of iterNonTestFrontendFiles('.css')) {
      const rel = path.relative(ROOT, file);
      const text = fs.readFileSync(file, 'utf8');
      const lines = text.split(/\r?\n/);
      for (let i = 0; i < lines.length; i++) {
        if (/transition\s*:[^;]*\ball\b/.test(lines[i])) {
          violations.push(`${rel}:${i + 1}: forbidden transition: all`);
        }
      }
      for (const [name, body] of extractKeyframesBlocks(text)) {
        for (const prop of LAYOUT_KEYFRAME_PROPERTIES) {
          if (new RegExp(`(?:^|[{;\\s])${escapeRegExp(prop)}\\s*:`).test(body)) {
            violations.push(`${rel}: @keyframes ${name} animates layout property ${prop}`);
          }
        }
        for (const match of body.matchAll(/blur\(\s*(\d+(?:\.\d+)?)px\s*\)/g)) {
          if (Number.parseFloat(match[1]) > 20.0) {
            violations.push(`${rel}: @keyframes ${name} animates blur(${match[1]}px) > 20px`);
          }
        }
      }
    }
    expect(violations, `CSS animation performance violations:\n${violations.join('\n')}`).toEqual([]);
  });

  it('frontend formatting and naming invariants', () => {
    const violations: string[] = [];
    const allowedNonPascal = new Set(['main.tsx', 'lazyView.tsx']);
    for (const file of iterNonTestFrontendFiles('.ts', '.tsx', '.css')) {
      const rel = path.relative(ROOT, file);
      if (fs.readFileSync(file, 'utf8').includes('\t')) {
        violations.push(`${rel}: contains tab characters instead of 2-space indentation`);
      }
      if (file.endsWith('.tsx') && !allowedNonPascal.has(path.basename(file))) {
        if (!/^[A-Z][A-Za-z0-9]*\.tsx$/.test(path.basename(file))) {
          violations.push(`${rel}: React component filename must be PascalCase`);
        }
      }
    }
    const allowedRootMarkdowns = new Set(['AGENTS.md', 'README.md', 'README.zh-CN.md']);
    const rootMarkdowns = trackedRootMarkdowns();
    expect(rootMarkdowns.filter((name) => !allowedRootMarkdowns.has(name))).toEqual([]);
    expect(violations, `Frontend formatting/naming violations:\n${violations.join('\n')}`).toEqual([]);
  });

  it('settings window has no internal lazy or Suspense boundaries', () => {
    const violations: string[] = [];
    for (const file of walkFiles(path.join(ROOT, 'src/settings'))) {
      if ((!file.endsWith('.ts') && !file.endsWith('.tsx')) || file.endsWith('.test.ts') || file.endsWith('.test.tsx')) {
        continue;
      }
      const text = fs.readFileSync(file, 'utf8');
      const rel = path.relative(ROOT, file);
      if (/\blazy\s*\(/.test(text)) violations.push(`${rel}: uses lazy()`);
      if (/\bSuspense\b/.test(text)) violations.push(`${rel}: uses Suspense`);
      if (/\bimport\s*\(/.test(text)) violations.push(`${rel}: uses dynamic import()`);
    }
    expect(violations, `Settings async boundaries must stay at the window level:\n${violations.join('\n')}`).toEqual([]);
  });

  it('frontend IPC invocations registered in manifest', () => {
    const buildRs = fs.readFileSync(path.join(ROOT, 'src-tauri/build.rs'), 'utf8');
    const manifestMatch = /AppManifest::new\(\)\.commands\(&\[([\s\S]*?)\]\)/.exec(buildRs);
    expect(manifestMatch).not.toBeNull();
    const manifestCmds = new Set([...manifestMatch![1].matchAll(/"([^"]+)"/g)].map((m) => m[1]));

    const appPermissionsToml = fs.readFileSync(path.join(ROOT, 'src-tauri/permissions/app.toml'), 'utf8');
    const allowedCmds = new Set<string>();
    for (const block of appPermissionsToml.matchAll(/commands\.allow\s*=\s*\[([\s\S]*?)\]/g)) {
      for (const cmd of block[1].matchAll(/"([^"]+)"/g)) {
        allowedCmds.add(cmd[1]);
      }
    }

    const unknown: string[] = [];
    for (const file of iterNonTestFrontendFiles('.ts', '.tsx')) {
      const text = fs.readFileSync(file, 'utf8');
      for (const match of text.matchAll(/\binvoke(?:<[^>]*>)?\(\s*'([a-z0-9_]+)'/g)) {
        const cmd = match[1];
        if (!manifestCmds.has(cmd)) {
          unknown.push(`${path.relative(ROOT, file)} invokes unregistered command '${cmd}'`);
        }
        if (!allowedCmds.has(cmd)) {
          unknown.push(`${path.relative(ROOT, file)} invokes command '${cmd}' missing from src-tauri/permissions/app.toml`);
        }
      }
    }
    expect(unknown, `Unregistered frontend IPC calls:\n${unknown.join('\n')}`).toEqual([]);
  });

  it('webview capabilities match Rust authorizations', () => {
    const appPermissionsToml = fs.readFileSync(path.join(ROOT, 'src-tauri/permissions/app.toml'), 'utf8');
    const permBlocks = new Map<string, Set<string>>();
    for (const match of appPermissionsToml.matchAll(/identifier\s*=\s*"([^"]+)"[\s\S]*?commands\.allow\s*=\s*\[([\s\S]*?)\]/g)) {
      const id = match[1];
      expect(permBlocks.has(id), `Duplicate permission identifier '${id}' in src-tauri/permissions/app.toml`).toBe(false);
      permBlocks.set(id, new Set([...match[2].matchAll(/"([^"]+)"/g)].map((m) => m[1])));
    }

    const capabilities = fs
      .readdirSync(path.join(ROOT, 'src-tauri/capabilities'))
      .filter((name) => name.endsWith('.json'))
      .sort()
      .map((name) => ({
        name,
        cap: JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/capabilities', name), 'utf8')) as {
          webviews?: string[];
          windows?: string[];
          permissions?: string[];
        },
      }));

    for (const { name, cap } of capabilities) {
      for (const perm of cap.permissions ?? []) {
        if (!perm.startsWith('core:')) {
          expect(
            permBlocks.has(perm),
            `src-tauri/capabilities/${name} references unknown permission '${perm}' missing from src-tauri/permissions/app.toml`,
          ).toBe(true);
        }
      }
    }

    const portableConf = JSON.parse(
      fs.readFileSync(path.join(ROOT, 'tests/native/tauri.portable-tests.conf.json'), 'utf8'),
    ) as {
      app?: { security?: { capabilities?: Array<{ identifier?: string; permissions?: string[] }> } };
    };
    for (const cap of portableConf.app?.security?.capabilities ?? []) {
      for (const perm of cap.permissions ?? []) {
        if (!perm.startsWith('core:')) {
          expect(
            permBlocks.has(perm),
            `tests/native/tauri.portable-tests.conf.json (${cap.identifier ?? 'unnamed'}) references unknown permission '${perm}' missing from src-tauri/permissions/app.toml`,
          ).toBe(true);
        }
      }
    }

    const webviewWindows: Record<string, string> = {
      translation: 'translation',
      clipboard: 'clipboard',
      'clipboard-detail': 'clipboard',
      settings: 'settings',
    };
    const aclByWebview = new Map<string, Set<string>>();
    for (const [webview, win] of Object.entries(webviewWindows)) {
      const matched: string[] = [];
      const cmds = new Set<string>();
      for (const { name, cap } of capabilities) {
        const applies = cap.webviews ? cap.webviews.includes(webview) : (cap.windows ?? []).includes(win);
        if (applies) {
          matched.push(name);
          for (const perm of cap.permissions ?? []) {
            for (const cmd of permBlocks.get(perm) ?? []) cmds.add(cmd);
          }
        }
      }
      expect(matched.length, `Webview '${webview}' is not matched by any capability file`).toBeGreaterThan(0);
      aclByWebview.set(webview, cmds);
    }

    const expandAuth = (expr: string): Set<string> => {
      if (expr.includes('ALL_WEBVIEWS')) return new Set(Object.keys(webviewWindows));
      if (expr.includes('FLOATING_WEBVIEWS')) return new Set(['translation', 'clipboard', 'clipboard-detail']);
      if (expr.includes('CLIPBOARD_WEBVIEWS')) return new Set(['clipboard', 'clipboard-detail']);
      return new Set([...expr.matchAll(/"([^"]+)"/g)].map((m) => m[1]));
    };

    const rustByWebview = new Map<string, Set<string>>();
    for (const wv of Object.keys(webviewWindows)) rustByWebview.set(wv, new Set());
    const excluded = new Set(['ui_tests.rs', 'portable_ui_tests.rs']);
    const rustSrcRoot = path.join(ROOT, 'src-tauri/src');
    for (const file of walkFiles(rustSrcRoot)) {
      if (!file.endsWith('.rs')) continue;
      const relParts = path.relative(rustSrcRoot, file).split(path.sep);
      if (excluded.has(path.basename(file)) || relParts.includes('bin')) continue;
      const prod = stripRustTestSections(fs.readFileSync(file, 'utf8'));
      const re = /#\[tauri::command\][\s\S]*?pub\s+(?:async\s+)?fn\s+([a-z0-9_]+)\s*\([\s\S]*?\)\s*(?:->[\s\S]*?)?\{/g;
      let match: RegExpExecArray | null;
      while ((match = re.exec(prod)) !== null) {
        const cmd = match[1];
        let idx = match.index + match[0].length;
        let depth = 1;
        while (idx < prod.length && depth > 0) {
          if (prod[idx] === '{') depth += 1;
          else if (prod[idx] === '}') depth -= 1;
          idx += 1;
        }
        const body = prod.slice(match.index + match[0].length, idx);
        const authExprs = [...body.matchAll(/authorize\(&window,\s*([^)]+)\)/g)].map((m) => m[1]);
        expect(authExprs.length, `${path.relative(ROOT, file)}::${cmd} is missing authorize(&window, ...)`).toBeGreaterThan(0);
        for (const expr of authExprs) {
          for (const wv of expandAuth(expr)) {
            rustByWebview.get(wv)?.add(cmd);
          }
        }
      }
    }

    const allowedSharedExtras: Record<string, Set<string>> = {
      'clipboard-detail': new Set(['clipboard_capture_set']),
    };
    const violations: string[] = [];
    for (const wv of Object.keys(webviewWindows)) {
      const rustSet = rustByWebview.get(wv)!;
      const aclSet = aclByWebview.get(wv)!;
      const extras = allowedSharedExtras[wv] ?? new Set<string>();
      const missing = [...rustSet].filter((c) => !aclSet.has(c)).sort();
      const extra = [...aclSet].filter((c) => !rustSet.has(c) && !extras.has(c)).sort();
      if (missing.length) violations.push(`Webview '${wv}': Rust authorizes but Tauri ACL denies: ${JSON.stringify(missing)}`);
      if (extra.length) violations.push(`Webview '${wv}': Tauri ACL allows but Rust denies: ${JSON.stringify(extra)}`);
    }

    const frontendDirs: Array<[string, string]> = [
      ['src/translation', 'translation'],
      ['src/clipboard', 'clipboard'],
      ['src/clipboard', 'clipboard-detail'],
      ['src/settings', 'settings'],
    ];
    const cmdCallRe = /\b(?:invoke(?:<[^>]*>)?|command(?:Ref\.current)?)\(\s*'([a-z0-9_]+)'/g;
    for (const [relDir, wv] of frontendDirs) {
      for (const file of walkFiles(path.join(ROOT, relDir))) {
        if ((!file.endsWith('.ts') && !file.endsWith('.tsx')) || file.endsWith('.test.ts') || file.endsWith('.test.tsx')) {
          continue;
        }
        const text = fs.readFileSync(file, 'utf8');
        const cmds = new Set([...text.matchAll(cmdCallRe)].map((m) => m[1]));
        for (const cmd of [...cmds].sort()) {
          if (!aclByWebview.get(wv)!.has(cmd)) {
            violations.push(`${path.relative(ROOT, file)} calls '${cmd}' which is not allowed by '${wv}' ACL`);
          }
        }
      }
    }
    expect(violations, `Webview capability / authorization mismatches:\n${violations.join('\n')}`).toEqual([]);
  });

  it('no blocking sleep inside Rust async fns', () => {
    const excluded = new Set(['ui_tests.rs', 'portable_ui_tests.rs']);
    const rustSrcRoot = path.join(ROOT, 'src-tauri/src');
    const violations: string[] = [];
    for (const file of walkFiles(rustSrcRoot)) {
      if (!file.endsWith('.rs')) continue;
      const relParts = path.relative(rustSrcRoot, file).split(path.sep);
      if (excluded.has(path.basename(file)) || relParts.includes('bin')) continue;
      const prod = stripRustTestSections(fs.readFileSync(file, 'utf8'));
      const re = /\basync\s+fn\s+([A-Za-z0-9_]+)/g;
      let match: RegExpExecArray | null;
      while ((match = re.exec(prod)) !== null) {
        const bracePos = prod.indexOf('{', match.index + match[0].length);
        if (bracePos === -1) continue;
        let depth = 1;
        let idx = bracePos + 1;
        while (idx < prod.length && depth > 0) {
          if (prod[idx] === '{') depth += 1;
          else if (prod[idx] === '}') depth -= 1;
          idx += 1;
        }
        if (prod.slice(bracePos, idx).includes('thread::sleep')) {
          violations.push(`${path.relative(ROOT, file)}::${match[1]} calls thread::sleep inside async fn`);
        }
      }
    }
    expect(violations, `Blocking sleep in async Rust:\n${violations.join('\n')}`).toEqual([]);
  });

  it('portable tooling tests avoid POSIX-only APIs', () => {
    const posixPatterns = [/\bprocess\.getuid\b/, /\bprocess\.geteuid\b/, /\bprocess\.getgid\b/, /\/dev\/console/];
    const violations: string[] = [];
    for (const file of walkFiles(path.join(ROOT, 'tests/tools'))) {
      if (!file.endsWith('.test.ts')) continue;
      const text = fs.readFileSync(file, 'utf8');
      for (const pat of posixPatterns) {
        if (pat.test(text)) {
          violations.push(`${path.relative(ROOT, file)} uses POSIX-only API (${pat})`);
        }
      }
    }
    expect(violations, `Portable tooling tests must not use POSIX-only APIs:\n${violations.join('\n')}`).toEqual([]);
  });

  it('tools and tests contain no legacy Python, JavaScript, or C sources', () => {
    const forbidden = new Set(['.py', '.js', '.mjs', '.cjs', '.c']);
    const violations: string[] = [];
    for (const dir of ['src', 'tools', 'tests']) {
      for (const file of walkFiles(path.join(ROOT, dir))) {
        if (forbidden.has(path.extname(file).toLowerCase())) {
          violations.push(path.relative(ROOT, file));
        }
      }
    }
    expect(violations, `Unexpected legacy language files:\n${violations.join('\n')}`).toEqual([]);
  });

  it('Rust tests use temp_dir for filesystem writes', () => {
    const patterns = [
      /fs::write\(\s*"\/tmp\//,
      /File::create\(\s*"\/tmp\//,
      /create_dir(?:_all)?\(\s*"\/tmp\//,
      /OpenOptions::new\(\)[^;]*\.open\(\s*"\/tmp\//,
    ];
    const violations: string[] = [];
    for (const file of walkFiles(path.join(ROOT, 'src-tauri/src'))) {
      if (!file.endsWith('.rs')) continue;
      const text = fs.readFileSync(file, 'utf8');
      for (const pat of patterns) {
        if (pat.test(text)) {
          violations.push(`${path.relative(ROOT, file)}: hardcoded /tmp filesystem write (${pat})`);
        }
      }
    }
    expect(violations, `Use std::env::temp_dir() instead of /tmp:\n${violations.join('\n')}`).toEqual([]);
  });

  it('app event listeners covered by frontend tests', () => {
    const appSrc = fs.readFileSync(path.join(ROOT, 'src/App.tsx'), 'utf8');
    const frontendTestSrc = walkFiles(path.join(ROOT, 'tests/frontend'))
      .filter((f) => f.endsWith('.ts') || f.endsWith('.tsx'))
      .map((f) => fs.readFileSync(f, 'utf8'))
      .join('\n');
    const events = [...new Set([...appSrc.matchAll(/listen(?:<[^>]+>)?\(\s*'([a-z0-9_]+)'/g)].map((m) => m[1]))].sort();
    expect(events.length).toBeGreaterThan(0);
    const missing = events.filter((event) => !frontendTestSrc.includes(`'${event}'`));
    expect(missing, `Events in src/App.tsx missing from tests/frontend/*: ${JSON.stringify(missing)}`).toEqual([]);
  });

  it('signing identity, bundle id, and dependency budget', () => {
    const tauriConf = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8')) as {
      identifier: string;
    };
    expect(tauriConf.identifier).toBe('com.namipaste.nami');
    const localApp = fs.readFileSync(path.join(ROOT, 'tools/local-app.ts'), 'utf8');
    expect(localApp).toContain('Nami Local Development');
    const pkg = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')) as {
      dependencies?: Record<string, string>;
    };
    const allowedDeps = new Set(['@tauri-apps/api', 'lucide-react', 'react', 'react-dom']);
    const extra = Object.keys(pkg.dependencies ?? {}).filter((dep) => !allowedDeps.has(dep)).sort();
    expect(extra, `Unexpected frontend runtime dependencies: ${JSON.stringify(extra)}`).toEqual([]);
  });

  it('no duplicate frontend test titles', () => {
    const duplicates: string[] = [];
    const files = [...walkFiles(path.join(ROOT, 'src')), ...walkFiles(path.join(ROOT, 'tests/frontend'))].filter(
      (f) => f.endsWith('.test.ts') || f.endsWith('.test.tsx'),
    );
    for (const file of files) {
      const text = fs.readFileSync(file, 'utf8');
      const seen = new Map<string, number>();
      for (const match of text.matchAll(/^\s*(?:it|test)\(\s*'([^']+)'/gm)) {
        seen.set(match[1], (seen.get(match[1]) ?? 0) + 1);
      }
      const dups = [...seen.entries()].filter(([, count]) => count > 1).map(([title]) => title);
      if (dups.length) duplicates.push(`${path.relative(ROOT, file)}: ${JSON.stringify(dups)}`);
    }
    expect(duplicates, `Duplicate frontend test titles found:\n${duplicates.join('\n')}`).toEqual([]);
  });

  it('frontend fs calls never hardcode machine paths', () => {
    const violations: string[] = [];
    const files = [...walkFiles(path.join(ROOT, 'src')), ...walkFiles(path.join(ROOT, 'tests/frontend'))].filter(
      (f) => f.endsWith('.ts') || f.endsWith('.tsx'),
    );
    for (const file of files) {
      for (const hit of findHardcodedMachinePathFsCalls(fs.readFileSync(file, 'utf8'))) {
        violations.push(`${path.relative(ROOT, file)}: ${hit}`);
      }
    }
    expect(violations, `Hardcoded machine paths in frontend fs calls:\n${violations.join('\n')}`).toEqual([]);
    expect(findHardcodedMachinePathFsCalls("readFileSync('/Users/apple/Work/Nami/src/styles.css', 'utf8')").length).toBe(1);
  });

  it('tools TypeScript files specify UTF-8 encoding for string text IO', () => {
    const violations: string[] = [];
    for (const file of walkFiles(path.join(ROOT, 'tools')).filter((f) => f.endsWith('.ts'))) {
      for (const hit of findUnencodedNodeTextIo(fs.readFileSync(file, 'utf8'))) {
        violations.push(`${path.relative(ROOT, file)}: ${hit}`);
      }
    }
    expect(violations, `Tool text IO missing explicit encoding:\n${violations.join('\n')}`).toEqual([]);
  });

  it('Rust tests use portable paths and drop DB handles before cleanup', () => {
    const violations: string[] = [];
    for (const file of walkFiles(path.join(ROOT, 'src-tauri/src')).filter((f) => f.endsWith('.rs'))) {
      for (const hit of findRustTestPortabilityViolations(fs.readFileSync(file, 'utf8'))) {
        violations.push(`${path.relative(ROOT, file)}: ${hit}`);
      }
    }
    expect(violations, `Rust test Windows-portability violations:\n${violations.join('\n')}`).toEqual([]);
    const sample =
      '#[test]\nfn bad_case() {\n'
      + '    let mut db = HistoryDatabase::open(&path).unwrap();\n'
      + '    rec.kind = "files".into();\n'
      + '    db.clipboard_insert(&record("id", r#"["/tmp/a.txt"]"#)).unwrap();\n'
      + '    std::fs::remove_dir_all(root).unwrap();\n'
      + '}\n';
    expect(findRustTestPortabilityViolations(sample)).toHaveLength(2);
  });

  it('Rust mock TCP servers with sleep avoid fixed-count deadlocks', () => {
    const violations: string[] = [];
    for (const file of walkFiles(path.join(ROOT, 'src-tauri/src')).filter((f) => f.endsWith('.rs'))) {
      for (const hit of findRustMockServerDeadlockRisks(fs.readFileSync(file, 'utf8'))) {
        violations.push(`${path.relative(ROOT, file)}: ${hit}`);
      }
    }
    expect(violations, `Mock TCP server deadlock risks:\n${violations.join('\n')}`).toEqual([]);
    const sample =
      '#[test]\nfn risky_server() {\n'
      + '    let server = std::thread::spawn(move || {\n'
      + '        for _ in 0..4 { let _ = listener.accept(); std::thread::sleep(d); }\n'
      + '    });\n'
      + '    server.join().unwrap();\n'
      + '}\n';
    expect(findRustMockServerDeadlockRisks(sample)).toHaveLength(1);
  });

  it('Tauri commands enforce webview authorization', () => {
    const cmdsDir = path.join(ROOT, 'src-tauri/src/commands');
    const cmdsTxt = fs.readdirSync(cmdsDir)
      .filter((f) => f.endsWith('.rs') && f !== 'tests.rs')
      .sort()
      .map((f) => fs.readFileSync(path.join(cmdsDir, f), 'utf8').replaceAll('\r\n', '\n'))
      .join('\n');
    const missing: string[] = [];
    const pattern =
      /#\[tauri::command\]\s*pub\s+(?:async\s+)?fn\s+([a-z0-9_]+)\s*\([\s\S]*?\)\s*->[^{]*\{([\s\S]*?)(?=\n#\[tauri::command\]|\n#\[cfg\(test\)\]|\s*$)/g;
    for (const match of cmdsTxt.matchAll(pattern)) {
      const name = match[1];
      const body = match[2];
      if (!body.slice(0, 800).includes('authorize(') && !body.slice(0, 800).includes('authorize_any(')) {
        missing.push(name);
      }
    }
    expect(missing, `Tauri commands missing authorize(...) check: ${JSON.stringify(missing)}`).toEqual([]);
  });

  it('Settings page heights stay aligned between TypeScript and Rust windows_common', () => {
    const settingsTs = fs.readFileSync(path.join(ROOT, 'src/settings/Settings.tsx'), 'utf8');
    const windowsCommonRs = fs.readFileSync(path.join(ROOT, 'src-tauri/src/windows_common.rs'), 'utf8');

    const parseTsTable = (constName: string): Record<string, number> => {
      const match = settingsTs.match(new RegExp(`export const ${constName}[^=]*=\\s*\\{([\\s\\S]*?)\\};`));
      expect(match, `Missing ${constName} in src/settings/Settings.tsx`).toBeTruthy();
      const entries: Record<string, number> = {};
      for (const row of match![1].matchAll(/(\w+)\s*:\s*(\d+)/g)) {
        entries[row[1]] = Number(row[2]);
      }
      return entries;
    };

    const parseRustBranch = (branchBlock: string): Record<string, number> => {
      const entries: Record<string, number> = {};
      for (const row of branchBlock.matchAll(/Some\("([^"]+)"(?:\s*\|\s*"[^"]+")*\)\s*=>\s*(\d+)\.0/g)) {
        entries[row[1]] = Number(row[2]);
      }
      const fallback = branchBlock.match(/_\s*=>\s*(\d+)\.0/);
      expect(fallback, 'Missing fallback height in windows_common.rs').toBeTruthy();
      entries.general = Number(fallback![1]);
      return entries;
    };

    const fnMatch = windowsCommonRs.match(
      /fn settings_initial_height_for_page_on[\s\S]*?if is_windows \{([\s\S]*?)\n    \} else \{([\s\S]*?)\n    \}/,
    );
    expect(fnMatch, 'Missing settings_initial_height_for_page_on in windows_common.rs').toBeTruthy();

    expect(parseRustBranch(fnMatch![1])).toEqual(parseTsTable('WINDOWS_SETTINGS_PAGE_HEIGHTS'));
    expect(parseRustBranch(fnMatch![2])).toEqual(parseTsTable('SETTINGS_PAGE_HEIGHTS'));
  });

  it('release packaging metadata and workflow security gates stay aligned', () => {
    const pkg = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')) as {
      version: string;
    };
    const tauriConf = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8')) as {
      version: string;
      bundle?: { homepage?: string; resources?: unknown };
    };
    const winConf = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.windows.conf.json'), 'utf8')) as {
      bundle?: { resources?: unknown; windows?: { bundleVCRuntime?: boolean } };
    };
    const cargoToml = fs.readFileSync(path.join(ROOT, 'src-tauri/Cargo.toml'), 'utf8');
    const packageSection = cargoToml.match(/(?:^|\r?\n)\[package\]\r?\n([\s\S]*?)(?=\r?\n\[|$)/)?.[1] ?? '';
    const cargoVersion = packageSection.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
    const cargoHomepage = packageSection.match(/^homepage\s*=\s*"([^"]+)"/m)?.[1];
    expect(tauriConf.version).toBe(pkg.version);
    expect(cargoVersion).toBe(pkg.version);
    expect(tauriConf.bundle?.homepage).toBe('https://namipaste.com');
    expect(cargoHomepage).toBe('https://namipaste.com');
    expect(winConf.bundle?.windows?.bundleVCRuntime).toBe(true);

    // Both configs must use object resource maps so RFC 7396 merge keeps THIRD_PARTY_NOTICES.md + models/ocr/.
    expect(Array.isArray(tauriConf.bundle?.resources)).toBe(false);
    expect(Array.isArray(winConf.bundle?.resources)).toBe(false);
    expect((tauriConf.bundle?.resources as Record<string, string>)['../docs/THIRD_PARTY_NOTICES.md']).toBe('THIRD_PARTY_NOTICES.md');
    expect((winConf.bundle?.resources as Record<string, string>)['resources/ocr-models/*']).toBe('models/ocr/');
    expect(fs.existsSync(path.join(ROOT, 'docs/THIRD_PARTY_NOTICES.md'))).toBe(true);

    const infoPlist = fs.readFileSync(path.join(ROOT, 'src-tauri/Info.plist'), 'utf8');
    const locBlock = infoPlist.match(/<key>CFBundleLocalizations<\/key>\s*<array>([\s\S]*?)<\/array>/)?.[1] ?? '';
    const locs = [...locBlock.matchAll(/<string>([^<]+)<\/string>/g)].map((m) => m[1]);
    expect(locs).toEqual(['en', 'zh-Hans']);

    const releaseYml = fs.readFileSync(path.join(ROOT, '.github/workflows/release.yml'), 'utf8');
    expect(releaseYml).toMatch(/^\s+requireSignedVersion\s*=\s*\$true$/m);
    expect(releaseYml).toContain('"target/release/DirectML.dll" = "DirectML.dll"');
    expect(releaseYml).toMatch(/\$importedUnbundledSidecars\b[^\n]*\$sidecarNames\s+-contains/);
    expect(releaseYml).toMatch(/\$forbiddenUnbundled\b[^\n]*DirectML/);
    expect(releaseYml).toMatch(/\$output\s*=\s*&\s*\$dumpbin\s+\/dependents\s+\$exePath[\s\S]*?if\s*\(\$LASTEXITCODE\s*-ne\s*0\)/);
    expect(releaseYml).toMatch(/trusted comment:/);
    expect(releaseYml).toContain('gh release delete-asset "$RELEASE_TAG"');
    expect(releaseYml).toMatch(/gh release edit "\$RELEASE_TAG"[\s\S]*?--target/);
    expect(releaseYml).not.toMatch(/actions\/(?:upload|download)-artifact@v[1-5]\b/);
    expect(releaseYml).toContain('actions/upload-artifact@v7');
    expect(releaseYml).toContain('actions/download-artifact@v8');
  });
});
