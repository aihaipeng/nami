import json
import os
from pathlib import Path
import subprocess
import sys

import pytest


@pytest.mark.skipif(sys.platform != 'darwin', reason='macOS libproc sampler')
def test_sampler_deduplicates_pids_and_never_publishes_partial_samples(tmp_path):
    exe = tmp_path / 'sample'
    source = Path(__file__).resolve().parents[2] / 'tools/macos-resource-sample.c'
    subprocess.run(['xcrun', 'clang', '-O2', '-Wall', '-Wextra', '-Werror', str(source), '-o', str(exe)], check=True)
    pid = str(os.getpid())
    sample = json.loads(subprocess.check_output([exe, pid, pid]))
    assert len(sample['processes']) == 1
    assert sample['attributed_footprint_bytes'] == sample['processes'][0]['footprint_bytes'] > 0
    assert sample['processes'][0]['start_abstime'] > 0
    for invalid in ('0', '-1', 'abc', str(2**31 - 1)):
        result = subprocess.run([exe, pid, invalid], capture_output=True)
        assert result.returncode and not result.stdout
