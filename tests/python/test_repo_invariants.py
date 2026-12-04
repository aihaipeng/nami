"""Executable repository invariants replacing prose rules."""
import json
from pathlib import Path
import re

import pytest

ROOT = Path(__file__).resolve().parents[2]
pytestmark = pytest.mark.dfx_diagnostics

LAYOUT_KEYFRAME_PROPERTIES = (
    'width', 'height', 'min-width', 'max-width', 'min-height', 'max-height',
    'top', 'right', 'bottom', 'left', 'margin', 'margin-top', 'margin-right',
    'margin-bottom', 'margin-left', 'padding', 'padding-top', 'padding-right',
    'padding-bottom', 'padding-left', 'border-width',
)


def _iter_non_test_frontend_files(*suffixes):
    for base in ('src',):
        for path in sorted((ROOT / base).rglob('*')):
            if not path.is_file() or path.suffix not in suffixes:
                continue
            if path.name.endswith(('.test.ts', '.test.tsx')):
                continue
            yield path


def _strip_rust_test_sections(source):
    """Strip #[cfg(test)] mod ... blocks so production-only checks stay accurate."""
    lines = source.splitlines()
    out = []
    skip_depth = None
    saw_cfg_test = False
    for line in lines:
        stripped = line.strip()
        if skip_depth is not None:
            skip_depth += line.count('{') - line.count('}')
            if skip_depth <= 0:
                skip_depth = None
            continue
        if stripped == '#[cfg(test)]':
            saw_cfg_test = True
            continue
        if saw_cfg_test:
            saw_cfg_test = False
            if '{' in line:
                skip_depth = line.count('{') - line.count('}')
                if skip_depth <= 0:
                    skip_depth = None
                continue
        out.append(line)
    return '\n'.join(out)


def _extract_keyframes_blocks(css_text):
    blocks = []
    for match in re.finditer(r'@keyframes\s+([A-Za-z0-9_-]+)\s*\{', css_text):
        start = match.end()
        depth = 1
        idx = start
        while idx < len(css_text) and depth > 0:
            if css_text[idx] == '{':
                depth += 1
            elif css_text[idx] == '}':
                depth -= 1
            idx += 1
        blocks.append((match.group(1), css_text[start:idx - 1]))
    return blocks


def test_no_banned_floating_feedback_ui():
    banned_patterns = (
        r'\bRecordFeedback\b',
        r'record-feedback',
        r'Content copied\. Press',
        r'内容已复制，请使用',
        r'The original file was moved or deleted',
    )
    violations = []
    for path in _iter_non_test_frontend_files('.ts', '.tsx', '.css'):
        text = path.read_text(encoding='utf-8')
        for pattern in banned_patterns:
            if re.search(pattern, text):
                violations.append(f'{path.relative_to(ROOT)}: matches {pattern}')
    assert not violations, 'Banned floating feedback UI/copy found:\n' + '\n'.join(violations)


def test_css_animation_performance_invariants():
    violations = []
    for path in _iter_non_test_frontend_files('.css'):
        rel = path.relative_to(ROOT)
        text = path.read_text(encoding='utf-8')
        for line_no, line in enumerate(text.splitlines(), 1):
            if re.search(r'transition\s*:[^;]*\ball\b', line):
                violations.append(f'{rel}:{line_no}: forbidden transition: all')
        for name, body in _extract_keyframes_blocks(text):
            for prop in LAYOUT_KEYFRAME_PROPERTIES:
                if re.search(rf'(?:^|[{{;\s]){re.escape(prop)}\s*:', body):
                    violations.append(f'{rel}: @keyframes {name} animates layout property {prop}')
            for blur in re.finditer(r'blur\(\s*(\d+(?:\.\d+)?)px\s*\)', body):
                if float(blur.group(1)) > 20.0:
                    violations.append(f'{rel}: @keyframes {name} animates blur({blur.group(1)}px) > 20px')
    assert not violations, 'CSS animation performance violations:\n' + '\n'.join(violations)


def test_frontend_formatting_and_naming_invariants():
    violations = []
    allowed_non_pascal_tsx = {'main.tsx', 'lazyView.tsx'}
    for path in _iter_non_test_frontend_files('.ts', '.tsx', '.css'):
        rel = path.relative_to(ROOT)
        if '\t' in path.read_text(encoding='utf-8'):
            violations.append(f'{rel}: contains tab characters instead of 2-space indentation')
        if path.suffix == '.tsx' and path.name not in allowed_non_pascal_tsx:
            if not re.match(r'^[A-Z][A-Za-z0-9]*\.tsx$', path.name):
                violations.append(f'{rel}: React component filename must be PascalCase')
    root_markdowns = sorted(p.name for p in ROOT.glob('*.md'))
    assert root_markdowns == ['AGENTS.md'] or root_markdowns == [], (
        f'Root directory must only contain AGENTS.md (if present), found: {root_markdowns}'
    )
    assert not violations, 'Frontend formatting/naming violations:\n' + '\n'.join(violations)


def test_frontend_ipc_invocations_registered_in_manifest():
    build_rs = (ROOT / 'src-tauri/build.rs').read_text(encoding='utf-8')
    manifest_match = re.search(r'AppManifest::new\(\)\.commands\(&\[(.*?)\]\)', build_rs, re.S)
    assert manifest_match, 'AppManifest::commands block missing from src-tauri/build.rs'
    manifest_cmds = set(re.findall(r'"([^"]+)"', manifest_match.group(1)))

    p0_toml = (ROOT / 'src-tauri/permissions/p0.toml').read_text(encoding='utf-8')
    allowed_cmds = set()
    for block in re.findall(r'commands\.allow\s*=\s*\[(.*?)\]', p0_toml, re.S):
        allowed_cmds.update(re.findall(r'"([^"]+)"', block))

    unknown = []
    for path in _iter_non_test_frontend_files('.ts', '.tsx'):
        text = path.read_text(encoding='utf-8')
        for cmd in re.findall(r"\binvoke(?:<[^>]*>)?\(\s*'([a-z0-9_]+)'", text):
            if cmd not in manifest_cmds:
                unknown.append(f'{path.relative_to(ROOT)} invokes unregistered command {cmd!r}')
            if cmd not in allowed_cmds:
                unknown.append(f'{path.relative_to(ROOT)} invokes command {cmd!r} missing from src-tauri/permissions/p0.toml')
    assert not unknown, 'Unregistered frontend IPC calls:\n' + '\n'.join(unknown)


def test_no_blocking_sleep_inside_rust_async_fns():
    excluded = {'ui_tests.rs', 'portable_ui_tests.rs'}
    violations = []
    for path in sorted((ROOT / 'src-tauri/src').rglob('*.rs')):
        if path.name in excluded or 'bin' in path.relative_to(ROOT / 'src-tauri/src').parts:
            continue
        prod = _strip_rust_test_sections(path.read_text(encoding='utf-8'))
        for match in re.finditer(r'\basync\s+fn\s+([A-Za-z0-9_]+)', prod):
            fn_name = match.group(1)
            brace_pos = prod.find('{', match.end())
            if brace_pos == -1:
                continue
            depth = 1
            idx = brace_pos + 1
            while idx < len(prod) and depth > 0:
                if prod[idx] == '{':
                    depth += 1
                elif prod[idx] == '}':
                    depth -= 1
                idx += 1
            body = prod[brace_pos:idx]
            if 'thread::sleep' in body:
                violations.append(f'{path.relative_to(ROOT)}::{fn_name} calls thread::sleep inside async fn')
    assert not violations, 'Blocking sleep in async Rust:\n' + '\n'.join(violations)


def test_portable_python_tests_avoid_posix_only_apis():
    posix_patterns = (r'\bos\.getuid\b', r'\bos\.geteuid\b', r'\bimport\s+fcntl\b', r'\bimport\s+pwd\b', r'\bimport\s+grp\b')
    violations = []
    for path in sorted((ROOT / 'tests/python').glob('test_*.py')):
        text = path.read_text(encoding='utf-8')
        if 'pytest.mark.native' in text or 'pytest.mark.signing' in text or "sys.platform != 'darwin'" in text:
            continue
        for pat in posix_patterns:
            if re.search(pat, text):
                violations.append(f'{path.relative_to(ROOT)} uses POSIX-only API ({pat})')
    assert not violations, 'Portable Python tests must not use POSIX-only APIs:\n' + '\n'.join(violations)


def test_rust_tests_use_temp_dir_for_filesystem_writes():
    write_patterns = (
        r'fs::write\(\s*"/tmp/',
        r'File::create\(\s*"/tmp/',
        r'create_dir(?:_all)?\(\s*"/tmp/',
        r'OpenOptions::new\(\)[^;]*\.open\(\s*"/tmp/',
    )
    violations = []
    for path in sorted((ROOT / 'src-tauri/src').rglob('*.rs')):
        text = path.read_text(encoding='utf-8')
        for pat in write_patterns:
            if re.search(pat, text):
                violations.append(f'{path.relative_to(ROOT)}: hardcoded /tmp filesystem write ({pat})')
    assert not violations, 'Use std::env::temp_dir() instead of /tmp:\n' + '\n'.join(violations)


def test_app_event_listeners_covered_by_frontend_tests():
    app_src = (ROOT / 'src/App.tsx').read_text(encoding='utf-8')
    frontend_test_src = '\n'.join(
        path.read_text(encoding='utf-8')
        for path in sorted((ROOT / 'tests/frontend').glob('*.ts*'))
    )
    events = sorted(set(re.findall(r"listen(?:<[^>]+>)?\(\s*'([a-z0-9_]+)'", app_src)))
    assert events, 'Expected listen(...) calls in src/App.tsx'
    missing = [event for event in events if f"'{event}'" not in frontend_test_src]
    assert not missing, (
        f'Events in src/App.tsx missing from tests/frontend/*: {missing}'
    )


def test_signing_identity_bundle_id_and_dependency_budget():
    tauri_conf = json.loads((ROOT / 'src-tauri/tauri.conf.json').read_text(encoding='utf-8'))
    assert tauri_conf['identifier'] == 'dev.local.nami'
    local_app = (ROOT / 'tools/local-app.py').read_text(encoding='utf-8')
    assert 'Nami Local Development' in local_app
    pkg = json.loads((ROOT / 'package.json').read_text(encoding='utf-8'))
    allowed_deps = {'@tauri-apps/api', 'lucide-react', 'react', 'react-dom'}
    extra = set(pkg.get('dependencies', {}).keys()) - allowed_deps
    assert not extra, f'Unexpected frontend runtime dependencies added without budget review: {sorted(extra)}'


def test_no_duplicate_frontend_test_titles():
    duplicates = []
    for path in sorted(list((ROOT / 'src').rglob('*.test.ts*')) + list((ROOT / 'tests/frontend').glob('*.test.ts*'))):
        text = path.read_text(encoding='utf-8')
        titles = re.findall(r"^\s*(?:it|test)\(\s*'([^']+)'", text, re.M)
        seen = {}
        for title in titles:
            seen[title] = seen.get(title, 0) + 1
        dups = [title for title, count in seen.items() if count > 1]
        if dups:
            duplicates.append(f'{path.relative_to(ROOT)}: {dups}')
    assert not duplicates, 'Duplicate frontend test titles found:\n' + '\n'.join(duplicates)


def test_tauri_commands_enforce_webview_authorization():
    cmds_txt = (ROOT / 'src-tauri/src/commands.rs').read_text(encoding='utf-8')
    missing = []
    pattern = re.compile(
        r'#\[tauri::command\]\s*pub\s+(?:async\s+)?fn\s+([a-z0-9_]+)\s*\(.*?\)\s*->[^{]*\{(.*?)(?=\n#\[tauri::command\]|\n#\[cfg\(test\)\]|\Z)',
        re.S,
    )
    for match in pattern.finditer(cmds_txt):
        name, body = match.group(1), match.group(2)
        if 'authorize(' not in body[:800] and 'authorize_any(' not in body[:800]:
            missing.append(name)
    assert not missing, f'Tauri commands missing authorize(...) check: {missing}'
