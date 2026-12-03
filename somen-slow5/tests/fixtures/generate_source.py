"""Writes a small POD5 with realistic metadata and its expected values.

Usage: python generate_source.py OUT_PREFIX OUT.json

Writes OUT_PREFIX-0.pod5 and OUT_PREFIX-1.pod5, one per run, because
blue-crab converts one run per POD5 file. slow5tools merge then joins them
into a BLOW5 with two read groups.

Covers what the SLOW5/BLOW5 reader must get right: two runs with different
sample rates and digitisations, every common end reason, signal at the i16
extremes, a one-sample read, and reads long enough to span StreamVByte
blocks. pore_type is "not_set" because blue-crab refuses anything else.
"""
import json
import sys
from datetime import datetime, timezone
from uuid import UUID

import numpy as np
import pod5

out_prefix, out_json = sys.argv[1], sys.argv[2]
rng = np.random.default_rng(42)


def run(index, sample_rate, adc_min, adc_max):
    t = datetime(2024, 1, 1, 12, index, tzinfo=timezone.utc)
    return pod5.RunInfo(
        acquisition_id=f"fixture-acquisition-{index}",
        acquisition_start_time=t,
        adc_max=adc_max,
        adc_min=adc_min,
        context_tags={"sample_frequency": str(sample_rate), "sequencing_kit": "sqk-lsk114"},
        experiment_name="somen-slow5-fixture",
        flow_cell_id=f"FIX00{index}",
        flow_cell_product_code="FLO-MIN114",
        protocol_name="sequencing/sequencing_MIN114_DNA_e8_2_400K",
        protocol_run_id=f"protocol-{index}",
        protocol_start_time=t,
        sample_id=f"sample-{index}",
        sample_rate=sample_rate,
        sequencing_kit="sqk-lsk114",
        sequencer_position="MN00000",
        sequencer_position_type="MinION Mk1B",
        software="somen fixture",
        system_name="fixture-host",
        system_type="fixture",
        tracking_id={"run_id": f"fixture-acquisition-{index}", "exp_start_time": t.isoformat()},
    )


runs = [run(0, 4000, -4096, 4095), run(1, 5000, 0, 2047)]
reasons = [
    pod5.EndReasonEnum.SIGNAL_POSITIVE,
    pod5.EndReasonEnum.UNBLOCK_MUX_CHANGE,
    pod5.EndReasonEnum.DATA_SERVICE_UNBLOCK_MUX_CHANGE,
    pod5.EndReasonEnum.MUX_CHANGE,
    pod5.EndReasonEnum.SIGNAL_NEGATIVE,
    pod5.EndReasonEnum.UNKNOWN,
]
lengths = [1, 3, 4, 5, 17, 1000, 4096, 12345, 20_000, 2_000]

expected = []
writers = [pod5.Writer(f"{out_prefix}-{k}.pod5") for k in range(len(runs))]
try:
    for i, n in enumerate(lengths):
        signal = (rng.normal(0, 40, n).cumsum() % 900 + 100).astype(np.int16)
        if n >= 4:
            signal[1], signal[2] = np.iinfo(np.int16).min, np.iinfo(np.int16).max
        r = runs[i % 2]
        reason = reasons[i % len(reasons)]
        read = pod5.Read(
            read_id=UUID(int=0x1000 + i),
            pore=pod5.Pore(channel=i * 37 % 512 + 1, well=i % 4 + 1, pore_type="not_set"),
            calibration=pod5.Calibration(offset=-240.0 + i, scale=0.17 + i / 1000),
            read_number=100 + i,
            start_sample=i * 250_000,
            median_before=180.5 + i,
            end_reason=pod5.EndReason.from_reason_with_default_forced(reason),
            run_info=r,
            signal=signal,
            tracked_scaling=pod5.pod5_types.ShiftScalePair(80.0 + i, 12.0),
            predicted_scaling=pod5.pod5_types.ShiftScalePair(81.0 + i, 13.0),
            num_reads_since_mux_change=i,
            time_since_mux_change=float(i) * 1.5,
            num_minknow_events=n // 10,
        )
        writers[i % 2].add_read(read)
        expected.append({
            "read_id": str(read.read_id),
            "acquisition_id": r.acquisition_id,
            "sample_rate": r.sample_rate,
            "digitisation": r.adc_max - r.adc_min + 1,
            "offset": read.calibration.offset,
            "scale": read.calibration.scale,
            "channel": read.pore.channel,
            "well": read.pore.well,
            "read_number": read.read_number,
            "start_sample": read.start_sample,
            "median_before": read.median_before,
            "end_reason": reason.name.lower(),
            "num_samples": n,
            "signal_sum": int(signal.astype(np.int64).sum()),
            "signal_head": signal[:5].tolist(),
            "signal_tail": signal[-5:].tolist(),
        })

finally:
    for writer in writers:
        writer.close()

with open(out_json, "w") as f:
    json.dump(expected, f, indent=1)
    f.write("\n")
