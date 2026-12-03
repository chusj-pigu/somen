# Benchmarks

Baseline for the ADR 0001 performance guard (`docs/adr/0001-noodles-api-mapping.md`).
Restructuring changes under somen-cbc must not regress these beyond noise.

Generate a large input (needs a Python with lib-pod5 wheels, 3.10 to 3.14):

```sh
uv run --python 3.13 --with pod5==0.3.36 somen-pod5/benches/generate_large.py /path/to/bench.pod5 20000
```

Run:

```sh
SOMEN_BENCH_POD5=/path/to/bench.pod5 cargo bench -p somen-pod5
```

Without `SOMEN_BENCH_POD5` the bench uses the small `real-vbz.pod5` fixture.

## Results (i7-12650H, 20k reads, 497 MB)

| bench | 2026-12-02 initial | after somen-8ze, somen-9an |
|---|---|---|
| `reader/open` | 46 ms | 33 ms |
| `reader/iterate_reads_fields` | 1.59 s | 1.9 ms |
| `reader/iterate_signal_rows_decode` | panicked | 4.18 s (8.7 s with ruzstd) |

| `reader/build_index` | - | 7.4 ms |
| `reader/query_every_7th_read_reversed` (2,858 ids) | - | 2.5 ms |

somen-8qt (2026-12-03) moved SVB16 decoding onto `svb`'s fused SIMD
decoder. Interleaved runs of `cargo run --release -p somen-pod5 --example
scan -- bench.pod5` on the same file went from 4.43 s to 2.64 s (mean of 5).
See `docs/research/raw-formats.md` for the comparison with BLOW5.
