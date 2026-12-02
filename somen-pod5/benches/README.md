# Benchmarks

Baseline for the ADR 0001 performance guard (`docs/adr/0001-noodles-api-mapping.md`).
Restructuring changes under somen-cbc must not regress these beyond noise.

Generate a large input (needs a Python with lib-pod5 wheels, 3.10 to 3.14):

```sh
uv run --python 3.13 --with pod5==0.3.36 somen-pod5/benches/generate_large.py /path/to/bench.pod5 20000
```

Run:

```sh
SOMEN_BENCH_POD5=/path/to/bench.pod5 cargo bench -p somen-pod5 --features backend
```

Without `SOMEN_BENCH_POD5` the bench uses the small `real-vbz.pod5` fixture.

## Baseline (2026-12-02, i7-12650H, 20k reads, 497 MB)

| bench | median |
|---|---|
| `reader/open` | 46 ms |
| `reader/iterate_reads_fields` | 1.59 s (somen-8ze: far too slow) |
| `reader/iterate_signal_rows_decode` | disabled, panics (somen-9an) |
