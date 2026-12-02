"""Checks that the reference pod5 library reads somen-written files.

Usage: uv run --python 3.13 --with pod5==0.3.36 python compat.py SRC DST [SRC DST END_REASON]...
Each DST must hold the same reads, signal and run info as SRC. If END_REASON
is given, every read in DST must have that end reason.
"""
import sys

import numpy as np
import pod5


def load(path):
    with pod5.Reader(path) as reader:
        return {
            str(r.read_id): (
                r.signal.copy(),
                r.end_reason.name,
                r.run_info.acquisition_id,
                r.run_info.sample_id,
                r.calibration.scale,
                r.pore.channel,
            )
            for r in reader.reads()
        }


args = sys.argv[1:]
i = 0
while i < len(args):
    src, dst = args[i], args[i + 1]
    end_reason = None
    if i + 2 < len(args) and not args[i + 2].endswith(".pod5"):
        end_reason = args[i + 2]
        i += 1
    i += 2
    a, b = load(src), load(dst)
    assert a.keys() == b.keys(), (len(a), len(b))
    for key in a:
        assert np.array_equal(a[key][0], b[key][0]), key
        assert a[key][2:] == b[key][2:], (a[key][2:], b[key][2:])
        if end_reason:
            assert b[key][1] == end_reason, b[key][1]
        else:
            assert a[key][1] == b[key][1]
    print(dst, "OK", len(a), "reads")
