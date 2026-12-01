# somen-pod5 test fixtures

These fixtures cover both the embedded Arrow IPC tables used by `IPCReader`
and complete POD5 files used by the public reader tests.

## Reference-generated reader fixtures

`generate.py` uses `pod5==0.3.36` with NumPy to generate:

| File | Contents |
|------|----------|
| `synthetic-{read,signal,run_info}.arrow` | Embedded IPC tables from a one-read, four-sample POD5 file. |
| `real-vbz.pod5` | Complete POD5 with VBZ-compressed signal. |
| `real-uncompressed.pod5` | The same reads and signal stored without compression. |
| `expected.json` | Reference batch and row counts, per-read metadata, signal row counts, and checksums of decoded little-endian i16 signal, as read by `pod5.Reader`. |

Despite the `real-` prefix, the two complete POD5 files contain synthetic
signal: seven reads with lengths 4, 1500, 2600, 999, 1000, 3100, and 17, two
run-info entries, fixed timestamps and UUIDs, and a fixed RNG seed. The script
sets read and signal batch sizes to 3 and 4, and caps a signal chunk at 1000
samples. Each file has 3 read batches (7 rows), 4 signal batches (13 rows), and
2 run-info batches (2 rows). Decoded signal checksums match between the files.

Regenerate with Python 3.11 from the repository root:

```bash
python3.11 -m venv /tmp/somen-pod5-fixtures
/tmp/somen-pod5-fixtures/bin/python -m pip install 'pod5==0.3.36' numpy
/tmp/somen-pod5-fixtures/bin/python somen-pod5/tests/fixtures/generate.py
```

The writer embeds a random file identifier, so regeneration may change the
binary fixtures. Test against the logical values in `expected.json`, not the
file bytes.

## Minimum structural and schema fixture set

`generate_minimum_set.py` writes additional embedded IPC tables and the split
POD5 pair. See its module docstring for coverage and prerequisites. It requires
network access, `git`, `git-lfs`, and a recent Python `pod5` package (0.3.49 was
used to read the newer schema fixtures).

- `version-v{0..6}-*.arrow`, `split-{1,2}.pod5`, and one side of
  `multi-run-info-*.arrow` come from the regression fixtures in
  [nanoporetech/pod5-file-format](https://github.com/nanoporetech/pod5-file-format)'s
  `test_data/`, © Oxford Nanopore Technologies PLC, MPL-2.0.
- `real-{read,signal,run_info}.arrow` and the other side of
  `multi-run-info-*.arrow` use a few reads from
  [nf-core/test-datasets](https://github.com/nf-core/test-datasets)'s `nanoseq`
  branch (`pod5/batch_0.pod5`), MIT licensed.
- `raw-signal-*.arrow`, `dictionary-variety-*.arrow`, and `multi-batch-*.arrow`
  are generated from synthetic reads.
