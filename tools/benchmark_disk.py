"""Inventory quiescent lab data roots without opening file contents or following links.

Pass all managed DB, media and cache roots for one app/lifecycle. st_blocks is
filesystem-reported allocation, not exclusive APFS physical space for clones.
"""
import argparse
import json
import os
from pathlib import Path
import stat


def measure(roots, *, max_entries=2_000_000, max_depth=64):
    roots = [Path(p).absolute() for p in roots]
    if not 1 <= len(roots) <= 32 or any(p.is_symlink() or not p.is_dir() for p in roots):
        raise ValueError('expected 1–32 existing, non-symlink data directories')
    roots = [p.resolve(strict=True) for p in roots]
    if any(a == b or a in b.parents or b in a.parents for i, a in enumerate(roots) for b in roots[i+1:]):
        raise ValueError('roots must be disjoint')
    groups = {}
    seen_links = set()
    entries = 0

    def visit(path, depth, root_device):
        nonlocal entries
        entries += 1
        if entries > max_entries or depth > max_depth:
            raise ValueError('inventory budget exceeded; sample is incomplete')
        before = os.stat(path, follow_symlinks=False)
        if before.st_dev != root_device:
            raise ValueError('unexpected mounted filesystem inside measured directory')
        mode = before.st_mode
        directory = stat.S_ISDIR(mode)
        if directory:
            category = 'directory_metadata'
        elif stat.S_ISLNK(mode):
            category = 'symlinks'
        elif stat.S_ISREG(mode):
            name = os.path.basename(path)
            category = ('wal' if name.endswith('-wal') else 'shm' if name.endswith('-shm')
                        else 'database' if name.endswith(('.db', '.sqlite', '.sqlite3')) else 'other_files')
        else:
            raise ValueError('unsupported special file; sample is incomplete')
        if not directory and before.st_nlink > 1:
            key = (before.st_dev, before.st_ino)
            if key in seen_links:
                return
            seen_links.add(key)
        bucket = groups.setdefault(category, {'entries': 0, 'logical_file_bytes': 0, 'allocated_bytes': 0})
        bucket['entries'] += 1
        bucket['logical_file_bytes'] += 0 if directory else before.st_size
        bucket['allocated_bytes'] += before.st_blocks * 512
        if directory:
            with os.scandir(path) as children:
                for child in children:
                    visit(child.path, depth + 1, root_device)
            after = os.stat(path, follow_symlinks=False)
            if (before.st_ino, before.st_mtime_ns) != (after.st_ino, after.st_mtime_ns):
                raise ValueError('directory changed during measurement')

    for root in roots:
        visit(root, 0, root.stat().st_dev)
    return {'logical_file_bytes': sum(b['logical_file_bytes'] for b in groups.values()),
            'allocated_bytes': sum(b['allocated_bytes'] for b in groups.values()), 'groups': groups}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('roots', nargs='+', type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(measure(args.roots), sort_keys=True))
    except (OSError, ValueError, AttributeError) as exc:
        parser.exit(1, f'incomplete disk measurement: {exc}\n')
