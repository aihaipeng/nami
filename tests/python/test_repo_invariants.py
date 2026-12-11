"""Executable repository invariants replacing prose rules."""
import ast
import json
from pathlib import Path
import re
import subprocess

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


def _tracked_root_markdowns():
    """Return tracked root-level Markdown files, ignoring gitignored local agent docs."""
    result = subprocess.run(
        ['git', 'ls-files', '--', ':(top)*.md'],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding='utf-8',
        check=False,
    )
    if result.returncode == 0:
        return sorted(line.strip() for line in result.stdout.splitlines() if line.strip())
    return sorted(
        p.name for p in ROOT.glob('*.md')
        if p.name not in {'AGENTS.md', 'CLAUDE.md'}
    )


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
    root_markdowns = _tracked_root_markdowns()
    assert root_markdowns == ['AGENTS.md'] or root_markdowns == [], (
        f'Root directory must only track AGENTS.md (if present), found: {root_markdowns}'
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


def test_webview_capabilities_match_rust_authorizations():
    p0_toml = (ROOT / 'src-tauri/permissions/p0.toml').read_text(encoding='utf-8')
    perm_blocks = {}
    for match in re.finditer(
        r'identifier\s*=\s*"([^"]+)".*?commands\.allow\s*=\s*\[(.*?)\]',
        p0_toml,
        re.S,
    ):
        perm_blocks[match.group(1)] = set(re.findall(r'"([^"]+)"', match.group(2)))

    capabilities = []
    for path in sorted((ROOT / 'src-tauri/capabilities').glob('*.json')):
        capabilities.append((path.name, json.loads(path.read_text(encoding='utf-8'))))

    webview_windows = {
        'translation': 'translation',
        'clipboard': 'clipboard',
        'clipboard-detail': 'clipboard',
        'settings': 'settings',
    }
    acl_by_webview = {}
    for webview, window in webview_windows.items():
        matched = []
        cmds = set()
        for name, cap in capabilities:
            webviews = cap.get('webviews')
            windows = cap.get('windows', [])
            applies = (webview in webviews) if webviews is not None else (window in windows)
            if applies:
                matched.append(name)
                for perm in cap.get('permissions', []):
                    cmds.update(perm_blocks.get(perm, set()))
        assert matched, f'Webview {webview!r} is not matched by any src-tauri/capabilities/*.json file'
        acl_by_webview[webview] = cmds

    def expand_auth(expr):
        if 'ALL_WEBVIEWS' in expr:
            return set(webview_windows)
        if 'FLOATING_WEBVIEWS' in expr:
            return {'translation', 'clipboard', 'clipboard-detail'}
        if 'CLIPBOARD_WEBVIEWS' in expr:
            return {'clipboard', 'clipboard-detail'}
        return set(re.findall(r'"([^"]+)"', expr))

    rust_by_webview = {wv: set() for wv in webview_windows}
    excluded = {'ui_tests.rs', 'portable_ui_tests.rs'}
    for path in sorted((ROOT / 'src-tauri/src').rglob('*.rs')):
        if path.name in excluded or 'bin' in path.relative_to(ROOT / 'src-tauri/src').parts:
            continue
        prod = _strip_rust_test_sections(path.read_text(encoding='utf-8'))
        for match in re.finditer(
            r'#\[tauri::command\][\s\S]*?pub\s+(?:async\s+)?fn\s+([a-z0-9_]+)\s*\([\s\S]*?\)\s*(?:->[\s\S]*?)?\{',
            prod,
        ):
            cmd = match.group(1)
            idx = match.end()
            depth = 1
            while idx < len(prod) and depth > 0:
                if prod[idx] == '{':
                    depth += 1
                elif prod[idx] == '}':
                    depth -= 1
                idx += 1
            body = prod[match.end():idx]
            auth_exprs = re.findall(r'authorize\(&window,\s*([^)]+)\)', body)
            assert auth_exprs, f'{path.relative_to(ROOT)}::{cmd} is missing authorize(&window, ...)'
            for expr in auth_exprs:
                for wv in expand_auth(expr):
                    if wv in rust_by_webview:
                        rust_by_webview[wv].add(cmd)

    # clipboard-detail shares allow-p0-clipboard with its parent window's clipboard webview.
    allowed_shared_extras = {
        'clipboard-detail': {'clipboard_capture_set'},
    }
    violations = []
    for wv in webview_windows:
        missing = sorted(rust_by_webview[wv] - acl_by_webview[wv])
        extra = sorted(acl_by_webview[wv] - rust_by_webview[wv] - allowed_shared_extras.get(wv, set()))
        if missing:
            violations.append(f'Webview {wv!r}: Rust authorizes but Tauri ACL denies: {missing}')
        if extra:
            violations.append(f'Webview {wv!r}: Tauri ACL allows but Rust denies: {extra}')

    frontend_dirs = [
        ('src/translation', 'translation'),
        ('src/clipboard', 'clipboard'),
        ('src/clipboard', 'clipboard-detail'),
        ('src/settings', 'settings'),
    ]
    cmd_call_re = re.compile(
        r"\b(?:invoke(?:<[^>]*>)?|command(?:Ref\.current)?)\(\s*'([a-z0-9_]+)'",
    )
    for rel_dir, wv in frontend_dirs:
        for path in sorted((ROOT / rel_dir).rglob('*')):
            if not path.is_file() or path.suffix not in ('.ts', '.tsx') or path.name.endswith(('.test.ts', '.test.tsx')):
                continue
            text = path.read_text(encoding='utf-8')
            for cmd in sorted(set(cmd_call_re.findall(text))):
                if cmd not in acl_by_webview[wv]:
                    violations.append(
                        f'{path.relative_to(ROOT)} calls {cmd!r} which is not allowed by {wv!r} ACL'
                    )
    assert not violations, 'Webview capability / authorization mismatches:\n' + '\n'.join(violations)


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


def _extract_rust_test_fns(source):
    """Yield (fn_name, body) for each #[test] function in a Rust source file."""
    for match in re.finditer(r'#\[test\](?:\s*#\[[^\]]+\])*\s*(?:async\s+)?fn\s+([A-Za-z0-9_]+)\s*\([^)]*\)[^{]*\{', source):
        fn_name = match.group(1)
        start = match.end()
        depth = 1
        idx = start
        while idx < len(source) and depth > 0:
            if source[idx] == '{':
                depth += 1
            elif source[idx] == '}':
                depth -= 1
            idx += 1
        yield fn_name, source[start:idx - 1]


def find_hardcoded_machine_path_fs_calls(text):
    pattern = re.compile(
        r'\b(?:readFileSync|writeFileSync|readFile|writeFile|existsSync|statSync|readdirSync|openSync)\s*\(\s*[\'"`](?:/Users/|/home/|[A-Za-z]:[/\\]Users[/\\])'
    )
    return [
        f'line {line_no}: {line.strip()}'
        for line_no, line in enumerate(text.splitlines(), 1)
        if pattern.search(line)
    ]


def find_unencoded_python_text_io(text):
    tree = ast.parse(text)
    violations = []
    for node in ast.walk(tree):
        if not isinstance(node, ast.Call) or not isinstance(node.func, ast.Attribute):
            continue
        method = node.func.attr
        if method not in {'read_text', 'write_text'}:
            continue
        has_encoding_kw = any(kw.arg == 'encoding' for kw in node.keywords)
        pos_threshold = 1 if method == 'read_text' else 2
        if not has_encoding_kw and len(node.args) < pos_threshold:
            violations.append(f'line {node.lineno}: .{method}() missing explicit encoding="utf-8"')
    return violations


def find_rust_test_portability_violations(text):
    violations = []
    posix_file_literal = re.compile(r'["\'](?:/tmp/|/synthetic/)')
    file_api = re.compile(r'clipboard_insert|clipboard_set_directory_paths|ClipboardFileRepresentation')
    for fn_name, body in _extract_rust_test_fns(text):
        if 'kind' in body and '"files"' in body and file_api.search(body) and 'INSERT INTO' not in body:
            if posix_file_literal.search(body):
                violations.append(f'{fn_name}: hardcoded POSIX path in files-kind test record')
        opens_disk_db = (
            'HistoryDatabase::open(' in body
            and 'Path::new(":memory:")' not in body
        )
        remove_match = re.search(r'\bremove_dir_all\([^)]*\)\s*\.unwrap\(\)', body)
        if opens_disk_db and remove_match:
            before_remove = body[:remove_match.start()]
            has_drop = 'drop(' in before_remove
            # Also allow DB opened exclusively inside an inner block that closed before remove_dir_all.
            last_open = before_remove.rfind('HistoryDatabase::open(')
            after_last_open = before_remove[last_open:]
            closed_inner_scope = after_last_open.count('}') > after_last_open.count('{')
            if not has_drop and not closed_inner_scope:
                violations.append(f'{fn_name}: remove_dir_all().unwrap() without dropping file-backed HistoryDatabase first')
    return violations


def find_rust_mock_server_deadlock_risks(text):
    violations = []
    for fn_name, body in _extract_rust_test_fns(text):
        if 'listener.accept()' not in body or 'thread::sleep' not in body or 'server.join()' not in body:
            continue
        if re.search(r'for\s+_\s+in\s+0\.\.\d+', body) and 'break' not in body and 'set_nonblocking' not in body:
            violations.append(f'{fn_name}: fixed-count listener.accept() loop with thread::sleep can deadlock on timeout')
    return violations


def test_frontend_fs_calls_never_hardcode_machine_paths():
    violations = []
    files = list((ROOT / 'src').rglob('*')) + list((ROOT / 'tests/frontend').rglob('*'))
    for path in sorted(files):
        if not path.is_file() or path.suffix not in {'.ts', '.tsx', '.js', '.mjs'}:
            continue
        rel = path.relative_to(ROOT)
        for hit in find_hardcoded_machine_path_fs_calls(path.read_text(encoding='utf-8')):
            violations.append(f'{rel}: {hit}')
    assert not violations, 'Hardcoded machine paths in frontend fs calls:\n' + '\n'.join(violations)
    assert find_hardcoded_machine_path_fs_calls("readFileSync('/Users/apple/Work/Nami/src/styles.css', 'utf8')")


def test_python_files_specify_utf8_encoding_for_text_io():
    violations = []
    files = sorted(list((ROOT / 'tests/python').glob('*.py')) + list((ROOT / 'tools').glob('*.py')))
    for path in files:
        rel = path.relative_to(ROOT)
        for hit in find_unencoded_python_text_io(path.read_text(encoding='utf-8')):
            violations.append(f'{rel}: {hit}')
    assert not violations, 'Python text IO missing explicit encoding:\n' + '\n'.join(violations)
    assert find_unencoded_python_text_io("p.read_text()\np.write_text('x')") == [
        'line 1: .read_text() missing explicit encoding="utf-8"',
        'line 2: .write_text() missing explicit encoding="utf-8"',
    ]


def test_rust_tests_use_portable_paths_and_drop_db_handles_before_cleanup():
    violations = []
    for path in sorted((ROOT / 'src-tauri/src').rglob('*.rs')):
        rel = path.relative_to(ROOT)
        for hit in find_rust_test_portability_violations(path.read_text(encoding='utf-8')):
            violations.append(f'{rel}: {hit}')
    assert not violations, 'Rust test Windows-portability violations:\n' + '\n'.join(violations)
    sample = (
        '#[test]\nfn bad_case() {\n'
        '    let mut db = HistoryDatabase::open(&path).unwrap();\n'
        '    rec.kind = "files".into();\n'
        '    db.clipboard_insert(&record("id", r#"["/tmp/a.txt"]"#)).unwrap();\n'
        '    std::fs::remove_dir_all(root).unwrap();\n'
        '}\n'
    )
    assert len(find_rust_test_portability_violations(sample)) == 2


def test_rust_mock_tcp_servers_with_sleep_avoid_fixed_count_deadlocks():
    violations = []
    for path in sorted((ROOT / 'src-tauri/src').rglob('*.rs')):
        rel = path.relative_to(ROOT)
        for hit in find_rust_mock_server_deadlock_risks(path.read_text(encoding='utf-8')):
            violations.append(f'{rel}: {hit}')
    assert not violations, 'Mock TCP server deadlock risks:\n' + '\n'.join(violations)
    sample = (
        '#[test]\nfn risky_server() {\n'
        '    let server = std::thread::spawn(move || {\n'
        '        for _ in 0..4 { let _ = listener.accept(); std::thread::sleep(d); }\n'
        '    });\n'
        '    server.join().unwrap();\n'
        '}\n'
    )
    assert len(find_rust_mock_server_deadlock_risks(sample)) == 1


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
