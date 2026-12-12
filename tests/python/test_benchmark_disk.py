import importlib.util
import os
from pathlib import Path

import pytest

spec = importlib.util.spec_from_file_location('benchmark_disk', Path(__file__).resolve().parents[2] / 'tools/benchmark_disk.py')
benchmark = importlib.util.module_from_spec(spec)
spec.loader.exec_module(benchmark)
measure = benchmark.measure


@pytest.mark.skipif(os.name != 'posix', reason='POSIX filesystem allocation measurement')
def test_measure_counts_wal_shm_and_shared_files_once_without_following_symlinks(tmp_path):
    root = tmp_path / 'app'
    root.mkdir()
    db = root / 'history.sqlite3'
    db.write_bytes(b'x' * 128)
    (root / 'history.sqlite3-wal').write_bytes(b'w' * 64)
    (root / 'history.sqlite3-shm').write_bytes(b's' * 32)
    media = root / 'a.png'
    media.write_bytes(b'p' * 16)
    os.link(media, root / 'b.png')
    outside = tmp_path / 'outside'
    outside.mkdir()
    (outside / 'private').write_bytes(b'z' * 8192)
    link = root / 'link'
    link.symlink_to(outside, target_is_directory=True)
    report = measure([root])
    groups = report['groups']
    assert report['logical_file_bytes'] == 240 + link.lstat().st_size
    assert groups['wal']['logical_file_bytes'] == 64 and groups['shm']['logical_file_bytes'] == 32
    assert groups['other_files']['entries'] == 1
    unique = [root, db, root / 'history.sqlite3-wal', root / 'history.sqlite3-shm', media, link]
    assert report['allocated_bytes'] == sum(p.lstat().st_blocks * 512 for p in unique)
    with pytest.raises(ValueError, match='budget'):
        measure([root], max_entries=2)
    with pytest.raises(ValueError, match='disjoint'):
        measure([root, tmp_path])
