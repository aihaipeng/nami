#!/usr/bin/env python3
"""Fast incremental Git hooks that catch CI failures locally without running builds."""
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
ZERO_SHA = '0' * 40
FRONTEND_CONFIGS = {'package.json', 'vite.config.ts', 'tsconfig.json'}
FRONTEND_RELATED_SUFFIXES = {'.ts', '.tsx', '.css', '.json', '.js', '.mjs'}


def project_python(root=ROOT, windows=None):
    if windows is None:
        windows = os.name == 'nt'
    venv_python = root / '.venv' / ('Scripts/python.exe' if windows else 'bin/python')
    return str(venv_python) if venv_python.is_file() else sys.executable


def hook_env(base_env=None):
    env = dict(os.environ if base_env is None else base_env)
    extra = [
        Path.home() / '.cargo/bin',
        Path('/opt/homebrew/bin'),
        Path('/usr/local/bin'),
    ]
    current = env.get('PATH', '').split(os.pathsep) if env.get('PATH') else []
    prefix = [str(p) for p in extra if p.is_dir() and str(p) not in current]
    if prefix:
        env['PATH'] = os.pathsep.join([*prefix, *current])
    return env


def git_lines(*args, env=None):
    result = subprocess.run(
        ['git', *args],
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
        encoding='utf-8',
        check=False,
    )
    if result.returncode != 0:
        return []
    return [line.strip() for line in result.stdout.splitlines() if line.strip()]


def parse_push_refs(stdin_text):
    refs = []
    for raw in stdin_text.splitlines():
        parts = raw.strip().split()
        if len(parts) == 4:
            refs.append(tuple(parts))
    return refs


def collect_push_changed_files(refs, env=None):
    files = []
    seen = set()
    active_refs = [(l_ref, l_sha, r_ref, r_sha) for l_ref, l_sha, r_ref, r_sha in refs if l_sha != ZERO_SHA]
    if refs and not active_refs:
        return []

    ranges = []
    if active_refs:
        for _l_ref, l_sha, _r_ref, r_sha in active_refs:
            has_remote = r_sha != ZERO_SHA and bool(git_lines('rev-parse', '--verify', f'{r_sha}^{{commit}}', env=env))
            if has_remote:
                ranges.append(f'{r_sha}..{l_sha}')
            else:
                base = git_lines('merge-base', 'origin/main', l_sha, env=env)
                ranges.append(f'{base[0]}..{l_sha}' if base else f'{l_sha}~1..{l_sha}')
    else:
        upstream = git_lines('rev-parse', '--abbrev-ref', '--symbolic-full-name', '@{u}', env=env)
        if upstream:
            ranges.append(f'{upstream[0]}..HEAD')
        else:
            ranges.append('HEAD~1..HEAD')

    for rev_range in ranges:
        for path in git_lines('diff', '--name-only', rev_range, env=env):
            if path not in seen:
                seen.add(path)
                files.append(path)
    return files


def plan_pre_commit_commands(staged_files, python):
    commands = [
        [python, '-m', 'pytest', '-q', 'tests/python/test_repo_invariants.py'],
    ]
    if any(path.startswith('src-tauri/') and path.endswith('.rs') for path in staged_files):
        commands.append(['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'])
    return commands


def plan_pre_push_commands(changed_files, python, root=ROOT, windows=None):
    if windows is None:
        windows = os.name == 'nt'
    npm = 'npm.cmd' if windows else 'npm'
    commands = [
        [python, '-m', 'pytest', '-q', '-m', 'not native and not signing and not tools'],
    ]

    frontend_changed = [
        path for path in changed_files
        if path.startswith(('src/', 'tests/frontend/')) or path in FRONTEND_CONFIGS
    ]
    if frontend_changed:
        commands.append([npm, 'run', 'typecheck'])
        related_targets = [
            path for path in frontend_changed
            if Path(path).suffix in FRONTEND_RELATED_SUFFIXES and (root / path).is_file()
        ]
        if related_targets:
            commands.append([npm, 'exec', '--', 'vitest', 'related', '--run', '--passWithNoTests', *related_targets])

    rust_changed = [path for path in changed_files if path.startswith('src-tauri/')]
    if rust_changed:
        commands.append(['cargo', 'fmt', '--manifest-path', 'src-tauri/Cargo.toml', '--check'])
        commands.append([
            'cargo', 'clippy', '--manifest-path', 'src-tauri/Cargo.toml',
            '--all-targets', '--', '-D', 'warnings',
        ])

    return commands


def tracked_dirty_files(env=None):
    unstaged = git_lines('diff', '--name-only', env=env)
    staged = git_lines('diff', '--cached', '--name-only', env=env)
    return sorted(set(unstaged) | set(staged))


def run_commands(commands, env):
    for command in commands:
        print('+ ' + ' '.join(command), flush=True)
        result = subprocess.run(command, cwd=ROOT, env=env)
        if result.returncode != 0:
            return result.returncode
    return 0


def run_pre_commit(env):
    staged = git_lines('diff', '--cached', '--name-only', '--diff-filter=ACMR', env=env)
    if not staged:
        return 0
    return run_commands(plan_pre_commit_commands(staged, project_python()), env)


def run_pre_push(env, stdin_text=''):
    if env.get('NAMI_ALLOW_DIRTY_PUSH') != '1':
        dirty = tracked_dirty_files(env=env)
        if dirty:
            print('pre-push blocked: uncommitted changes in tracked files can mask broken commits:', file=sys.stderr)
            for path in dirty:
                print(f'  - {path}', file=sys.stderr)
            print('Commit or stash them first, or bypass with NAMI_ALLOW_DIRTY_PUSH=1 / git push --no-verify.', file=sys.stderr)
            return 1

    refs = parse_push_refs(stdin_text)
    if refs and all(local_sha == ZERO_SHA for _, local_sha, _, _ in refs):
        return 0

    changed = collect_push_changed_files(refs, env=env)
    return run_commands(plan_pre_push_commands(changed, project_python()), env)


def main(argv=None):
    args = sys.argv[1:] if argv is None else argv
    if len(args) != 1 or args[0] not in {'pre-commit', 'pre-push'}:
        raise SystemExit('Usage: python tools/git-hooks.py pre-commit|pre-push')
    env = hook_env()
    if args[0] == 'pre-commit':
        return run_pre_commit(env)
    stdin_text = '' if sys.stdin.isatty() else sys.stdin.read()
    return run_pre_push(env, stdin_text=stdin_text)


if __name__ == '__main__':
    raise SystemExit(main())
