"""Generate synthetic POD5 and its three embedded IPC files with pod5 0.3.36."""
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import UUID

import numpy as np
import pod5

out = Path(__file__).parent
t = datetime(2024, 1, 1, tzinfo=timezone.utc)
run = pod5.RunInfo(
    acquisition_id="synthetic-acquisition", acquisition_start_time=t,
    adc_max=8191, adc_min=-8192, context_tags={"sample": "synthetic"},
    experiment_name="synthetic", flow_cell_id="FAKE001", flow_cell_product_code="synthetic",
    protocol_name="synthetic", protocol_run_id="synthetic-run", protocol_start_time=t,
    sample_id="synthetic", sample_rate=4000, sequencing_kit="synthetic",
    sequencer_position="X1", sequencer_position_type="synthetic", software="fixture",
    system_name="synthetic", system_type="synthetic", tracking_id={},
)
read = pod5.Read(
    read_id=UUID("00000000-0000-0000-0000-000000000001"),
    pore=pod5.Pore(channel=1, well=1, pore_type="synthetic"),
    calibration=pod5.Calibration(offset=0.0, scale=1.0), read_number=1,
    start_sample=0, median_before=0.0,
    end_reason=pod5.EndReason(pod5.EndReasonEnum.UNKNOWN, False), run_info=run,
    signal=np.array([0, 1, -1, 100], dtype=np.int16),
)
with TemporaryDirectory() as tmp:
    path = Path(tmp) / "synthetic.pod5"
    with pod5.Writer(path, software_name="somen synthetic fixture") as writer:
        writer.add_read(read)
    with pod5.Reader(path) as reader:
        data = path.read_bytes()
        for name in ("read", "signal", "run_info"):
            location = getattr(reader.inner_file_reader, f"get_file_{name}_table_location")()
            (out / f"synthetic-{name}.arrow").write_bytes(data[location.offset:location.offset + location.length])

# ---------------------------------------------------------------------------
# Complete .pod5 fixtures (VBZ and uncompressed) plus expected.json sidecar.
# pod5.Writer does not expose batch/chunk sizes, so wrap the binding's
# create_file to shrink them and force multiple batches and multi-row signals.
import hashlib
import json

import pod5.writer as pod5_writer

READ_BATCH, SIGNAL_BATCH, CHUNK = 3, 4, 1000
_create_file = pod5_writer.p5b.create_file


def _create_small_batches(path, software, options):
    options.read_table_batch_size = READ_BATCH
    options.signal_table_batch_size = SIGNAL_BATCH
    options.max_signal_chunk_size = CHUNK
    return _create_file(path, software, options)


pod5_writer.p5b.create_file = _create_small_batches


def make_run(i):
    return pod5.RunInfo(
        acquisition_id=f"fixture-acquisition-{i}", acquisition_start_time=t,
        adc_max=4095, adc_min=-4096, context_tags={"sample": f"fixture-{i}"},
        experiment_name="fixture", flow_cell_id=f"FIX00{i}", flow_cell_product_code="FLO-FIX",
        protocol_name="fixture", protocol_run_id=f"fixture-run-{i}", protocol_start_time=t,
        sample_id=f"fixture-{i}", sample_rate=4000 + 1000 * i, sequencing_kit="fixture",
        sequencer_position="X1", sequencer_position_type="fixture", software="fixture",
        system_name="fixture", system_type="fixture", tracking_id={"run": str(i)},
    )


runs = [make_run(0), make_run(1)]
rng = np.random.default_rng(20241201)
lengths = [4, 1500, 2600, 999, 1000, 3100, 17]
reads = []
for i, n in enumerate(lengths):
    sig = (rng.normal(0, 300, n).cumsum() / 10).clip(-4096, 4095).astype(np.int16)
    reads.append(pod5.Read(
        read_id=UUID(f"00000000-0000-4000-8000-{i + 1:012d}"),
        pore=pod5.Pore(channel=1 + i % 3, well=1 + i % 2, pore_type="fixture"),
        calibration=pod5.Calibration(offset=-200.0 + i, scale=0.25), read_number=100 + i,
        start_sample=10_000 * i, median_before=200.0 + i,
        end_reason=pod5.EndReason(pod5.EndReasonEnum.SIGNAL_POSITIVE, False),
        run_info=runs[i % 2], signal=sig,
    ))


def describe(path):
    with pod5.Reader(path) as r:
        tables = {"read": r.read_table, "signal": r.signal_table, "run_info": r.run_info_table}
        info = {
            "batch_counts": {k: v.num_record_batches for k, v in tables.items()},
            "row_counts": {k: v.read_all().num_rows for k, v in tables.items()},
            "reads": [],
        }
        for rec in r.reads(preload={"samples_count"}):
            sig = rec.signal.astype("<i2")
            info["reads"].append({
                "read_id": str(rec.read_id), "read_number": rec.read_number,
                "channel": rec.pore.channel, "well": rec.pore.well,
                "num_samples": rec.num_samples, "signal_rows": len(rec.signal_rows),
                "run_info_acquisition_id": rec.run_info.acquisition_id,
                "signal_sha256": hashlib.sha256(sig.tobytes()).hexdigest(),
                "first_samples": [int(x) for x in sig[:4]],
            })
        return info


expected = {"pod5_version": pod5.__version__,
            "writer_options": {"read_table_batch_size": READ_BATCH,
                               "signal_table_batch_size": SIGNAL_BATCH,
                               "max_signal_chunk_size": CHUNK},
            "files": {}}
for name, kind in (("real-vbz.pod5", pod5.SignalType.VbzSignal),
                   ("real-uncompressed.pod5", pod5.SignalType.UncompressedSignal)):
    path = out / name
    path.unlink(missing_ok=True)
    with pod5.Writer(path, software_name="somen fixture", signal_compression_type=kind) as w:
        w.add_reads(reads)
    expected["files"][name] = describe(path)
    expected["files"][name]["signal_compression"] = kind.name
(out / "expected.json").write_text(json.dumps(expected, indent=2) + "\n")
