"""Write a large synthetic VBZ-compressed POD5 file for benchmarks.

Usage: uv run --python 3.13 --with pod5==0.3.36 benches/generate_large.py OUT.pod5 [READS]
"""
import sys
from datetime import datetime, timezone
from uuid import UUID

import numpy as np
import pod5

out = sys.argv[1]
count = int(sys.argv[2]) if len(sys.argv) > 2 else 20_000
rng = np.random.default_rng(0)
t = datetime(2024, 1, 1, tzinfo=timezone.utc)
run = pod5.RunInfo(
    acquisition_id="bench-acquisition", acquisition_start_time=t,
    adc_max=8191, adc_min=-8192, context_tags={"sample": "bench", "sample_frequency": "5000"},
    experiment_name="bench", flow_cell_id="BENCH01", flow_cell_product_code="bench",
    protocol_name="bench", protocol_run_id="bench-run", protocol_start_time=t,
    sample_id="bench", sample_rate=5000, sequencing_kit="bench",
    sequencer_position="X1", sequencer_position_type="bench", software="somen-bench",
    system_name="bench", system_type="bench", tracking_id={},
)
with pod5.Writer(out) as writer:
    for i in range(count):
        # Signal lengths vary from about 4k to 40k samples, like real reads.
        n = int(rng.integers(4_000, 40_000))
        signal = (rng.normal(0, 60, n).cumsum() % 800 + 200).astype(np.int16)
        writer.add_read(pod5.Read(
            read_id=UUID(int=i + 1),
            pore=pod5.Pore(channel=i % 512 + 1, well=1, pore_type="not_set"),  # blue-crab p2s accepts only not_set
            calibration=pod5.Calibration(offset=-240.0, scale=0.18), read_number=i,
            start_sample=i * 50_000, median_before=200.0,
            end_reason=pod5.EndReason(pod5.EndReasonEnum.SIGNAL_POSITIVE, False),
            run_info=run, signal=signal,
        ))
