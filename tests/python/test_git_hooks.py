"""Unit tests for fast incremental Git hook planning and dirty-tree protection."""
import importlib.util
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
pytestmark = pytest.mark.dfx_diagnostics


def _load_hooks_module():
    spec = importlib.util.spec_from_file_location('git_hooks', ROOT / 'tools/git-hooks.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_pre_commit_plans_invariants_and_rustfmt_only_when_rust_staged():
    hooks = _load_hooks_module()
    py_only = hooks.plan_pre_commit_commands(['src/App.tsx'], '/venv/python')
    assert py_only == [['/venv/python', '-m', 'pytest', '-q', 'tests/python/test_repo_invariants.py']]

    with_rust = hooks.plan_pre_commit_commands(['src-tauri/src/windows.rs'], '/venv/python')
    assert with_rust == [
        ['/venv/python', '-m', 'pytest', '-q', 'tests/python/test_repo_invariants.py'],
        ['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'],
    ]


def test_pre_push_plans_incremental_checks_without_local_builds():
    hooks = _load_hooks_module()

    docs_only = hooks.plan_pre_push_commands(['AGENTS.md'], '/venv/python', root=ROOT, windows=False)
    assert docs_only == [['/venv/python', '-m', 'pytest', '-q', '-m', 'not native and not signing and not tools']]

    fe_cmds = hooks.plan_pre_push_commands(
        ['src/settings/autoSave.ts', 'src/deleted-file.ts'],
        '/venv/python',
        root=ROOT,
        windows=False,
    )
    assert fe_cmds == [
        ['/venv/python', '-m', 'pytest', '-q', '-m', 'not native and not signing and not tools'],
        ['npm', 'run', 'typecheck'],
        ['npm', 'exec', '--', 'vitest', 'related', '--run', '--passWithNoTests', 'src/settings/autoSave.ts'],
    ]

    rs_cmds = hooks.plan_pre_push_commands(['src-tauri/src/windows.rs'], '/venv/python', root=ROOT, windows=False)
    assert rs_cmds == [
        ['/venv/python', '-m', 'pytest', '-q', '-m', 'not native and not signing and not tools'],
        ['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'],
        ['cargo', 'clippy', '--manifest-path', 'src-tauri/Cargo.toml', '--all-targets', '--', '-D', 'warnings'],
    ]
    # Never schedule slow full builds or packaging inside git hooks.
    flat = ' '.join(' '.join(cmd) for cmd in [*fe_cmds, *rs_cmds])
    assert 'vite build' not in flat and 'tauri build' not in flat and 'build:app' not in flat and 'npm run build' not in flat


def test_pre_push_blocks_dirty_tracked_files_unless_explicitly_allowed(monkeypatch, capsys):
    hooks = _load_hooks_module()
    monkeypatch.setattr(hooks, 'tracked_dirty_files', lambda env=None: ['tests/frontend/translation-service-ui.test.tsx'])
    assert hooks.run_pre_push(env={}) == 1
    assert 'translation-service-ui.test.tsx' in capsys.readouterr().err

    executed = []
    monkeypatch.setattr(hooks, 'collect_push_changed_files', lambda refs, env=None: ['AGENTS.md'])
    monkeypatch.setattr(hooks, 'run_commands', lambda cmds, env: executed.append(cmds) or 0)
    assert hooks.run_pre_push(env={'NAMI_ALLOW_DIRTY_PUSH': '1'}) == 0
    assert len(executed) == 1


def test_pre_push_skips_branch_deletion_ref(monkeypatch):
    hooks = _load_hooks_module()
    monkeypatch.setattr(hooks, 'tracked_dirty_files', lambda env=None: [])
    called = []
    monkeypatch.setattr(hooks, 'run_commands', lambda cmds, env: called.append(cmds) or 0)
    stdin_text = f'refs/heads/old {hooks.ZERO_SHA} refs/heads/old {"a" * 40}\n'
    assert hooks.run_pre_push(env={}, stdin_text=stdin_text) == 0
    assert not called
