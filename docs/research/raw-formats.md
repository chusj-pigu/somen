# Raw nanopore signal formats: research notes

Status: research, December 2026, reviewed against primary sources on
2026-12-03 (see [Review against primary sources](#review-against-primary-sources)).
Feeds [ADR 0002](../adr/0002-raw-format-crates.md) (Accepted) and the bd epic
`somen-ikx`.

somen reads and writes POD5. Users also hold FAST5 archives and SLOW5/BLOW5
files, and want to inspect and convert them with the same tools (Nagashi).
This note records what each format is, where its specification lives, what
Rust support exists, and how its fields map onto POD5.

## Summary

| | POD5 | BLOW5 / SLOW5 | FAST5 |
| --- | --- | --- | --- |
| Owner | ONT | Gamaarachchi et al. (Garvan, UNSW) | ONT |
| Status | Current ONT output | Active, community | Retired by ONT |
| Container | Arrow IPC tables + flatbuffer footer | Custom: binary (BLOW5) or TSV text (SLOW5) | HDF5 |
| Signal codec | VBZ (16-bit StreamVByte, zig-zag delta, zstd) | none, svb-zd, ex-zd; record zlib or zstd | gzip or VBZ (HDF5 filter 32020) |
| Random access | Read table + signal row index | Separate `.idx` file | HDF5 group lookup |
| Spec | Arrow schemas + flatbuffer in pod5-file-format | PDF at hasindu2008.github.io/slow5specs | No formal spec. ONT docs and "FAST5 demystified" |
| Reference impl | pod5 (C++/Python) | slow5lib (C), slow5tools | h5py + vbz plugin, ont_fast5_api |
| somen support | read + write | planned: read, write | planned: read only |

## FAST5

**Status.** ONT has retired FAST5. MinKNOW stopped writing it from 25.09
(MinKNOW user guide). Dorado 1.0 removed FAST5 input, and current Dorado
docs point users to Dorado 0.9.6 or earlier for FAST5. ONT's output
specification labels it deprecated and superseded by POD5. Large archives
remain, so the useful operations are inspect, extract and convert to POD5.
Writing FAST5 has no audience.

**Structure.** HDF5. Two layouts:

- *Multi-read* (from about September 2018, up to 4000 reads per file): one
  `read_<uuid>` group per read at the root, each with `Raw` (read attributes
  and the `Signal` int16 dataset), `channel_id` (calibration), and
  run-wide `context_tags` and `tracking_id` groups that are usually links
  to the first read's groups. The root has `file_version` ("2.0" to "2.3"
  seen) and, from 2.2, `file_type = "multi-read"`. Each read group carries
  `run_id` and, from 2.2, `pore_type`.
- *Single-read* (older, no longer written by ONT): `Raw/Reads/Read_<n>/Signal`
  plus `UniqueGlobalKey/{channel_id,context_tags,tracking_id}`. `pod5
  convert fast5` refuses these; users must run `ont_fast5_api`'s
  `single_to_multi_fast5` first. Reading them directly is a somen extra.
- Either may carry `Analyses/` (basecalls, events). Out of scope.

See `somen-fast5/src/layout.rs` for the paths and attribute names.

**Compression.** `Signal` is a chunked dataset with either gzip (HDF5
filter 1) or VBZ (registered filter 32020). The filter's client values are
`vbz_version, padding, integer_size, zig_zag, zstd_level`, normally
`0,0,2,1,1`. Each compressed chunk is a 4-byte little-endian original size in
bytes (`VbzSizedHeader`) followed by the zstd frame of 16-bit StreamVByte
zig-zag deltas. That inner stream is POD5's VBZ codec, so somen's decoder
applies after stripping the 4-byte header. VBZ version 1 (half-byte and
zero-byte coding) exists in the plugin but is not what MinKNOW wrote. The
reader should reject it with a clear error until a sample appears.
Chunks are independent: zig-zag delta restarts at each chunk.

**Rust options.**

| Crate | Kind | Notes |
| --- | --- | --- |
| `hdf5-metno` 0.15 | bindings to libhdf5 (C) | Maintained fork of hdf5-rust. Needs libhdf5 at build and run time and the ONT VBZ plugin for 32020. Rules out static musl builds. |
| `hdf5-reader` 0.13 | pure Rust, read-only | Part of roteiro-gis/netcdf-rust. ~33k lines. Has a public `FilterRegistry` with `register(id, fn)`, so VBZ can be plugged in as filter 32020. Superblock v0-v3. |
| `rust-hdf5` 0.7 | pure Rust, read/write | ~136k lines, active, has `read_chunk_raw` (undecoded chunk bytes). Larger dependency. |
| `hdf5-pure-rust` 0.3 | pure Rust | Early release, warns about corruption risk. Not suitable yet. |

**Recommendation.** Read-only `somen-fast5` on `hdf5-reader`, registering
somen's VBZ decoder as filter 32020. Fallback: `rust-hdf5` with
`read_chunk_raw` and decoding in somen. Both keep the build pure Rust. Gate
the choice on a spike (somen-ikx.9) over real MinKNOW multi-read files with
VBZ and gzip, and single-read files, including the hard-linked groups.
Compare signal and metadata against `pod5 convert fast5` output.

## SLOW5 / BLOW5

**Status.** Active community format (Gamaarachchi et al., Nature
Biotechnology 2022; slow5tools, Genome Biology 2023; ex-zd compression,
Genome Research 2025). slow5lib 1.5.0 (August 2026) is current. Used by
Buttery-eel, f5c, Sigfish and others, and by ENA submissions.

**Versions.** The spec document is v1.0.0, but slow5lib still writes file
version 0.2.0 and treats 1.0.0 as equal to 0.2.0 on read. Read anything up
to 1.0.0, write 0.2.0 so older slow5lib builds accept our files.

**Structure.** A header then one record per read. SLOW5 is TSV text, BLOW5
its binary equivalent (the SAM/BAM relationship).

- Header: `#slow5_version`, `#num_read_groups`, then `@attribute` lines with
  one column per read group (run), `.` where a group lacks the attribute.
  The last two header lines are always `#` column types then `#` column
  names. Read groups play the role of POD5 run info; a record's
  `read_group` is a 0-based index into the header columns.
- Record primary fields: `read_id`, `read_group`, `digitisation`, `offset`,
  `range`, `sampling_rate`, `len_raw_signal`, `raw_signal`.
- Auxiliary fields, declared by `#type` and `#name` header lines, in any
  order: commonly `channel_number` (char*), `median_before` (double),
  `read_number` (int32), `start_mux` (uint8), `start_time` (uint64),
  `end_reason` (enum). POD5-derived files add `tracked_scaling_*`,
  `predicted_scaling_*` (float), `num_reads_since_mux_change` (uint32),
  `time_since_mux_change` (float) and `num_minknow_events` (uint64).
- Types: signed and unsigned 8 to 64-bit integers, float, double, char, and
  1D arrays of each (`char*` is a string), plus `enum{a,b,c}` (8-bit, values
  by declaration order). Missing values are `.` in SLOW5 and a sentinel in
  BLOW5: the type's MAX for integers and enum (255), NaN for floats, `\0`
  for char, length 0 for arrays.
- BLOW5 file: a fixed 68-byte prefix (magic `BLOW5\x01`; version
  major, minor, patch; record compression byte; read group count u32; signal
  compression byte from 0.2.0; zero-filled reserved bytes to offset 63;
  header text length u32 at offset 64), then the header text, then records,
  then the end marker `5WOLB`. Little-endian throughout. The header text is
  the SLOW5 header without its first two lines, which the prefix already
  holds. The prefix is implemented in `somen-slow5/src/header.rs`.
- BLOW5 record: a u64 `len_blow5_rec` (bytes of the record as stored, after
  compression), then the record: read id length u16, read id, read group
  u32, four f64 (digitisation, offset, range, sampling rate), u64
  `len_raw_signal`, the signal, then aux fields in header order. Arrays carry
  a u64 element count first.
- **Gotcha:** with signal compression, the stored `len_raw_signal` is the
  compressed signal's length in *bytes*, not the sample count (slow5lib
  `slow5_rec_to_mem` / `slow5_rec_parse`). The sample count is the u32 at the
  start of the svb-zd payload. The spec table does not say this. Counting
  samples therefore needs the record decompressed, though not the signal
  decoded.
- Index `<file>.blow5.idx` / `<file>.slow5.idx`: magic `SLOW5IDX\x01`,
  version (3 bytes), reserved to offset 64, then per read: id length u16,
  id, offset u64 (of `len_blow5_rec` for BLOW5), size u64 (record + 8 for
  BLOW5), and the end marker `XDI5WOLS`.

**Compression.** Two layers, each record compressed independently so reads
decode in parallel. The signal is encoded first, then the whole record:

| Byte | Record compression | Signal compression |
| --- | --- | --- |
| 0 | none | none |
| 1 | zlib (zlib-wrapped DEFLATE, default level) | svb-zd |
| 2 | zstd (one frame with content size) | ex-zd (slow5lib 1.3+) |
| 250, 251 | slow5lib developer-only hacks, "output files may be useless" | same |

somen treats 250 and 251 like any other unknown byte: a clear error. The
default is zlib + svb-zd; slow5tools recommends zstd + svb-zd as similar to
VBZ and slightly smaller and faster.

svb-zd, from slow5lib `ptr_compress_svb_zd`: widen i16 samples to i32,
zig-zag delta with initial value 0, encode as 32-bit "classic" StreamVByte
(Lemire), and prefix the u32 element count. POD5's VBZ uses 16-bit
StreamVByte instead, so **the two are not byte-compatible** even though the
pipelines look alike: converting BLOW5 to POD5 decodes and re-encodes the
signal. ex-zd is lossless on its input; slow5tools can apply lossy bit
reduction before it. somen should read it but not offer the lossy mode.

**Rust options.**

| Crate | Kind | Notes |
| --- | --- | --- |
| `slow5` 0.12 / `slow5lib-sys` | bindings to slow5lib (C) | By bsaintjo. Needs a C toolchain, and slow5lib's StreamVByte expects SSSE3 or NEON by default. |
| `slow5lib` 0.1 | pure Rust | Psy-Fer/slow5lib-rs, claims byte-identical output to the C library. New (v0.1.0). Depends on `svb`, `flate2`, `zstd`, `rayon`, `thiserror`. |
| `svb` 0.3 | pure Rust codecs | Psy-Fer/svb. StreamVByte u16/u32/u64 with SIMD and ready-made VBZ, SVB-ZD and ex-zd pipelines, claimed wire-compatible with POD5 and slow5lib. No dependencies. Also relevant to somen-8qt (SIMD VBZ). |

The rnabioco/escapepod-rs project is planning pure-Rust SLOW5/BLOW5
read/write and POD5 conversion. They rule out the C bindings for static musl
builds and `cargo publish`. Their issue lists format details to confirm
against slow5lib source, since the PDF spec lags the code.

**Recommendation.** Write `somen-slow5` in somen's own noodles style, with
typed errors and a streaming reader, so all three formats share one API
shape. For the signal codecs, decide in a spike (somen-ikx.4):

1. Depend on `svb` for svb-zd and ex-zd if it passes byte-compatibility
   tests against slow5tools output and is at least as fast as a direct port.
   This also gives a SIMD VBZ candidate for POD5 (somen-8qt).
2. Otherwise port the codecs from slow5lib (MIT).

Don't build on `slow5lib` 0.1 directly yet. It is new, has its own API
style, and would leave somen with two reader designs. Revisit once it
matures. Don't use the C bindings, for the same static-build reasons
escapepod-rs gives.

**Spike result (somen-ikx.4): use `svb`.** Benchmarks in
`somen-slow5/benches/codec.rs` (criterion, one core, synthetic
nanopore-like signal):

| Decoder | 4,000 samples | 50,000 | 400,000 |
| --- | --- | --- | --- |
| svb-zd, scalar port of slow5lib | 71 Melem/s | 55 | 72 |
| svb-zd, `svb` 3-pass | 72 (439 with SIMD) | 59 (446) | 68 (491) |
| svb-zd, `svb` fused | 220 (1,033 with SIMD) | 188 (1,040) | 172 (1,040) |
| ex-zd, `svb` | 286 (528 with SIMD) | 265 (537) | 226 (423) |
| ex-zd, `svb` fused | 238 (691 with SIMD) | 243 (734) | 203 (472) |

The first numbers were measured without `svb`'s `simd-auto` feature, which
is off by default, so they are svb's scalar fallbacks. somen-8qt turned
`simd-auto` on (runtime AVX2/SSSE3 detection on x86-64, NEON on AArch64);
the numbers in brackets are with it.

| zstd record (svb-zd body) | 4,000 samples | 50,000 |
| --- | --- | --- |
| libzstd, new context per record | 205 MiB/s | 506 |
| libzstd, reused context | 311 | 709 |
| `ruzstd` (pure Rust) | 81 | 97 |

Decisions:

- svb-zd decodes with `svb::decode_svbzd_fused_into`, about 14x the
  scalar port with SIMD. ex-zd uses `svb::decode_exzd_fused_into`, which
  is faster than the 3-pass decoder once SIMD is on (somen-8qt). The
  scalar port stays as a test oracle.
- Every fixture slow5tools 1.5.0 wrote decodes to the source POD5 signal,
  and every truncation of an svb-zd or ex-zd payload returns an error.
- zstd records use libzstd through the `zstd` crate with one context per
  thread, as somen-pod5 does for VBZ. `ruzstd` is 4 to 7 times slower.
  `zstd-sys` compiles the vendored C source statically, so static musl
  builds still work, but it needs a C compiler. That is the one exception
  to "no C libraries", shared with somen-pod5.
- The `rust-zstd` feature (somen-pod5 and somen-slow5) switches to
  `libzstd-rs-sys` 0.0.1-prerelease.2, the Trifecta Tech Foundation's Rust
  port of libzstd, through `zstd` 0.14's `rust-backend`. All tests pass
  with it, including the POD5 reference-reader and VBZ cases. Measured
  against C libzstd 1.6.0, interleaved runs on a noisy shared VM:

  | Workload | Rust port / C |
  | --- | --- |
  | BLOW5 scan, metadata only (zstd dominated), 15 rounds | 0.88 to 1.01 (median of paired ratios) |
  | BLOW5 scan, full decode, 15 rounds | 0.95 to 1.01 |
  | POD5 full signal decode, 3 rounds | 0.96 (median) |
  | zstd level 1 compression of a record, best of 3 | 1.05 to 1.10 |

  Decompression is at parity within the run-to-run noise (about 10 to
  20 percent here). Compression is about 5 to 10 percent slower. Caveat:
  on x86-64 Unix the port still assembles one file
  (`huf_decompress_amd64.S`) with `cc`, so it removes the C sources but
  not the need for a C toolchain there. It stays opt-in until upstream
  leaves prerelease.
- zlib uses `flate2` with its default pure-Rust `miniz_oxide` backend.
  The `zlib-rs` backend measured no faster on this data.

End to end, on the 20,000-read benchmark file (`generate_large.py`,
441 M samples), converted with blue-crab 0.4 and slow5tools 1.5.0, one
thread, warm page cache, `examples/scan.rs`:

| File | Size | Decode all signal | Metadata and sample counts only |
| --- | --- | --- | --- |
| POD5 (somen-pod5, scalar VBZ) | 497 MB | 3.3 s | |
| BLOW5 none, none | 886 MB | 0.8 s | 0.6 s |
| BLOW5 zlib, svb-zd | 503 MB | 6.9 to 8.4 s | 4.7 s |
| BLOW5 zstd, svb-zd | 503 MB | 4.6 s | 2.0 s |
| BLOW5 zstd, ex-zd | 493 MB | 4.3 s | 1.4 s |

For scale, `slow5tools view -t 1` takes 7.5 s to rewrite the zstd/svb-zd
file as uncompressed BLOW5 and 16.3 s for the zlib one (decode plus
write). Every file gives the same sample checksum. Record decompression
dominates for zlib.

### SIMD signal decoding (somen-8qt)

The table above used `svb` without its `simd-auto` feature, so every
`svb` decoder ran its scalar fallback. somen-8qt enabled `simd-auto` in
somen-pod5 and somen-slow5 and moved POD5 VBZ onto
`svb::decode_vbz_fused_into`, which decompresses into a reused per-thread
buffer instead of a fresh one per row. The somen scalar decoder stays as a
test oracle: on valid, truncated, lengthened and padded payloads both
decoders accept and reject the same inputs and give the same samples.

Interleaved runs of the same binaries (`somen-pod5/examples/scan.rs`,
`somen-slow5/examples/scan.rs`), full signal decode, one thread. The
machine was slower during this session than for the table above, so
compare within a row:

| File | Before | After | Runs |
| --- | --- | --- | --- |
| POD5 | 4.43 s | 2.64 s | 5 each |
| BLOW5 zstd, svb-zd | 4.86 s | 2.54 s | 4 each |
| BLOW5 zstd, ex-zd | 5.13 s | 3.65 s | 4 each |

Switching only the decoder (scalar to `svb` without `simd-auto`) changed
nothing for POD5 (4.47 s against 4.43 s). The gain is SIMD. With it,
zstd/svb-zd is the fastest compressed BLOW5 layout, and decoding POD5 and
zstd/svb-zd BLOW5 cost about the same. Changing ex-zd to the fused
decoder was within noise end to end (3.70 s against 3.78 s over 5
interleaved runs) and faster in the codec benchmark, so it is kept.

### Index and query (somen-ikx.6)

`somen_slow5::index` reads and writes the `.idx` format above, and
`Reader::build_index` / `Reader::query` follow somen-pod5: results in file
order, duplicates once, missing ids reported. Each fetched record's id and
size are checked against the index, so an index for another file is an
error rather than wrong records.

- Indexes built by somen-slow5 are byte-identical to `slow5tools index`
  1.5.0 output for every fixture and for the four 20,000-read benchmark
  files, and `slow5tools get --index` accepts them.
- Building an index decodes only read ids. zlib records are inflated just
  far enough to reach the id (miniz_oxide with a 64-byte non-wrapping output
  buffer; flate2's streaming API fills a 32 KiB window first, which is most
  of a typical record). zstd records are decompressed whole, as slow5lib
  does.
- Record lengths come from the file, so record buffers now grow with the
  bytes read instead of being allocated from the length prefix up front.

Benchmark files, one thread, warm cache, `examples/query.rs`:

| File | Build index (somen) | `slow5tools index` | Query every 7th read (2,858) | Filtered scan |
| --- | --- | --- | --- | --- |
| BLOW5 zlib, svb-zd | 0.62 to 0.71 s | 0.70 to 0.93 s | 1.4 to 3.1 s | 4.8 to 5.8 s |
| BLOW5 zstd, svb-zd | 1.7 to 1.8 s | 2.1 s | 0.54 to 1.06 s | 1.4 to 2.0 s |
| BLOW5 zstd, ex-zd | 1.3 to 1.4 s | 1.7 to 1.8 s | 0.9 to 1.9 s | 1.5 to 1.8 s |
| BLOW5 none, none | 0.49 to 0.55 s | 0.58 to 0.66 s | 0.34 to 0.46 s | 0.42 to 0.46 s |

Query and scan both decode the signal of the selected reads. Before the
prefix inflate, building a zlib index took 5.0 to 6.2 s. For comparison,
`slow5tools get -t 1` on the same 2,858 ids took 1.4 to 3.3 s including
writing them as uncompressed BLOW5.

The benchmark directory is on virtiofs, where one random 64 KiB read costs
about 90 us (a plain Python loop of 2,858 seek-and-read calls takes 0.26 to
0.29 s), so on this machine queries are bound by I/O latency. Query times
vary up to 2x between runs, more than scans, and the first query after
other file activity is the slowest; the ranges above cover three to six
runs each.

### Writer (somen-ikx.7)

`somen_slow5::io::writer` writes BLOW5 with every record and signal
compression pair, following the somen-pod5 writer (ADR 0001, sections 8
and 8a): `write_header`, `write_record(&RecordBuf, &samples)`,
`copy_record(&RecordBuf, &source)` (signal copied without decoding when the
compression matches) and an explicit `finish` that writes the end marker.
Header attributes are written in sorted key order, as slow5lib does.

Checked against slow5tools 1.5.0 on the fixtures:

- The prefix and header text are byte-identical for every pair, and so is
  every uncompressed record body (field layout, auxiliary sentinels, svb-zd
  and ex-zd coding).
- With `none` record compression the whole file, and the writer's index,
  are byte-identical to slow5tools output.
- zlib and zstd records differ in bytes: slow5tools uses C zlib (level 6
  matches it exactly) and an older bundled libzstd, while somen uses
  miniz_oxide and libzstd 1.6 at slow5lib's level 1. No libzstd 1.6 level
  reproduces the slow5tools frames.
- `slow5tools view`, `stats` and `get` read files written with all nine
  pairs; `view` to SLOW5 text gives output identical to viewing the
  slow5tools original.

Rewriting the 20,000-read zstd/svb-zd benchmark file, one thread, output
on the same virtiofs disk (`examples/copy.rs` against `slow5tools view -t 1
-c REC -s SIG`), two runs each:

| Output | somen, signal copied | somen, signal re-encoded | slow5tools |
| --- | --- | --- | --- |
| zstd, svb-zd | 5.6 to 6.9 s | 6.1 to 9.1 s | 8.0 to 8.5 s |
| zstd, ex-zd | 7.3 to 7.5 s | 8.9 to 9.4 s | 8.7 to 9.2 s |
| zlib, svb-zd | 29.0 to 30.0 s | 30.3 to 32.3 s | 32.6 to 33.7 s |

Output sizes are within 0.2% of slow5tools'. zlib is bound by DEFLATE
itself. Re-reading the zstd/svb-zd output gives the source checksum.

## Field mapping to POD5

Checked against pod5's `pod5_convert_from_fast5.py` (FAST5 to POD5) and the
SLOW5 spec appendix (POD5 to SLOW5 names).

| POD5 | FAST5 | SLOW5 / BLOW5 |
| --- | --- | --- |
| read `read_id` | `Raw.read_id` (string UUID) | `read_id` (any string) |
| read `read_number` | `Raw.read_number` (i32) | aux `read_number` (i32) |
| read `start_sample` | `Raw.start_time` (u64 samples) | aux `start_time` (u64) |
| read `num_samples` | `Raw.duration` (u32) | samples in `raw_signal` |
| read `channel` | `channel_id.channel_number` (string) | aux `channel_number` (char*) |
| read `well` | `Raw.start_mux` (u8) | aux `start_mux` (u8) |
| read `pore_type` | read group `pore_type` (2.2+) | none |
| read `median_before` | `Raw.median_before` (f64) | aux `median_before` |
| read `end_reason` | `Raw.end_reason` (HDF5 enum, 2.2+) | aux `end_reason` (enum) |
| read `calibration_offset` | `channel_id.offset` | `offset` |
| read `calibration_scale` | `channel_id.range / digitisation` | `range / digitisation` |
| read tracked/predicted scaling, mux change counters, `num_minknow_events` | optional `Raw` attributes of the same names | aux fields of the same names |
| run info `acquisition_id` | read group `run_id`, else `tracking_id.run_id` | `@run_id` (also `@acquisition_id` from POD5) |
| run info `acquisition_start_time` | `tracking_id.exp_start_time` (ISO 8601) | `@exp_start_time` or `@acquisition_start_time` |
| run info `protocol_start_time` | `tracking_id.protocol_start_time` | `@protocol_start_time` |
| run info `sample_rate` | `int(channel_id.sampling_rate)` | `sampling_rate` (per record) |
| run info `adc_min`, `adc_max` | guessed: digitisation 8192 gives -4096..4095 (MinION), else 0..2047 (PromethION) | `@adc_min`, `@adc_max` if present, else the same guess |
| run info `protocol_name` | `tracking_id.exp_script_name` | `@exp_script_name` or `@protocol_name` |
| run info `sequencer_position`, `sequencer_position_type` | `tracking_id.device_id`, `device_type` | old or new name |
| run info `system_name`, `system_type` | `tracking_id.host_product_serial_number`, `host_product_code` | old or new name |
| run info `flow_cell_id`, `flow_cell_product_code`, `sample_id`, `protocol_run_id` | `tracking_id.*` | `@*` |
| run info `sequencing_kit` | `context_tags.sequencing_kit` | `@sequencing_kit` |
| run info `context_tags`, `tracking_id` maps | all attributes of those groups | all `@` attributes |

Points to watch:

- **End reasons by label, not number.** FAST5's `end_reason` is an HDF5 enum
  whose numbering changed between versions: "FAST5 demystified" shows
  `signal_positive = 4`, while pod5's converter assumes
  `data_service_unblock_mux_change = 4, signal_positive = 5` and maps by
  subtracting 1. SLOW5 enum label order also varies by file. somen should
  read the enum labels from the HDF5 datatype or SLOW5 header and map by
  name: `partial` becomes `unknown`, everything else by identical name,
  unknown labels become `unknown` with a warning.
- **Types.** `sampling_rate` is a float in FAST5 and SLOW5 but `u16` in POD5,
  and `channel_number` is a string where POD5 has `u16`. Conversion must
  check that values are integral and fit, and fail clearly otherwise.
- **Read ids.** POD5 requires UUIDs; SLOW5 allows any string. Converting a
  non-UUID SLOW5 id to POD5 must fail clearly.
- **Calibration.** FAST5 and SLOW5 store `digitisation`, `offset` and
  `range`; POD5 stores `offset` and `scale = range / digitisation`.
  `somen_core::Calibration` handles both.
- **Run info.** FAST5 repeats run metadata per read (links in practice).
  SLOW5 has one column per read group and duplicates POD5's renamed keys
  under both names. Both collapse to POD5 run info keyed by run id.
- **Defaults.** POD5 fields with no source stay at pod5 convert's defaults:
  NaN scaling and open-pore levels, zero counters, empty strings, the Unix
  epoch for missing times.

## Test data

- BLOW5/SLOW5: slow5tools can generate files in each compression mode from
  POD5 or FAST5 input. Commit small fixtures (a few reads) for each
  combination, plus a checksum manifest.
- FAST5: real MinKNOW multi-read files with VBZ and gzip from file versions
  2.0 (no `end_reason`), 2.2 and 2.3 (different `end_reason` enums), and a
  single-read file. The pod5 Python package can write FAST5 from POD5 (`pod5 convert
  to_fast5`), but that needs the VBZ HDF5 plugin. Generate fixtures outside
  the repo and commit only small files.
- Round-trip checks: POD5 to BLOW5 to POD5 and FAST5 to POD5, compared
  field by field with the reference tools. The `tests/compat` harness in
  somen-pod5 is the pattern.

## Review against primary sources

On 2026-12-03 the notes above were checked against the code and documents
that define each format, not secondary summaries:

- SLOW5 spec v1.0.0 PDF and summary (slow5specs repo).
- slow5lib master (1.5.0): `slow5_defs.h`, `slow5_press.c`, `slow5_press.h`,
  `slow5.c`, `slow5_extra.h`.
- "FAST5 demystified" (slow5specs repo).
- nanoporetech/vbz_compression: `vbz.cpp`, `vbz.h`, `vbz_plugin.cpp`.
- nanoporetech/pod5-file-format: `pod5_convert_from_fast5.py`.

Corrections and additions from that review:

1. BLOW5 `len_raw_signal` holds the compressed byte length when the signal
   is compressed (not in the spec; in slow5lib).
2. slow5lib's current file version is still 0.2.0, with 1.0.0 accepted as
   equal. slow5lib itself is at 1.5.0, not 1.3.
3. FAST5 VBZ chunks carry a 4-byte original-size header before the VBZ
   stream; VBZ has versions 0 and 1 selected by the first filter value.
4. FAST5 end reason numbering differs between file versions, so mapping must
   use enum labels. pod5's own converter uses a fixed offset instead.
5. `pod5 convert fast5` supports multi-read files only, detects them by
   `file_type = "multi-read"` or `read_` groups, and guesses `adc_min` and
   `adc_max` from digitisation.
6. slow5lib reserves record and signal compression bytes 250 and 251 for
   unsupported developer experiments.
7. The BLOW5 header text omits `#slow5_version` and `#num_read_groups`.

## Sources

- SLOW5 specification: <https://hasindu2008.github.io/slow5specs>
- slow5lib: <https://github.com/hasindu2008/slow5lib>, slow5tools docs:
  <https://hasindu2008.github.io/slow5tools>
- Gamaarachchi et al., "Fast nanopore sequencing data analysis with SLOW5",
  Nat Biotechnol 2022. Samarasinghe et al., slow5tools, Genome Biol 2023.
  ex-zd compression, Genome Res 2025.
- "FAST5 demystified": <https://hasindu2008.github.io/slow5specs/fast5_demystified.pdf>
- VBZ HDF5 plugin: <https://github.com/nanoporetech/vbz_compression>
- ONT output specification (FAST5 deprecated), MinKNOW user guide (FAST5
  output discontinued from 25.09), Dorado changelog and docs (FAST5 removed
  in 1.0).
- Rust crates: `svb`, `slow5lib`, `slow5`, `hdf5-reader`, `rust-hdf5`,
  `hdf5-metno` on crates.io. `hdf5-reader` and `rust-hdf5` sources were
  inspected for filter-plugin and raw-chunk APIs.
- rnabioco/escapepod-rs issue 527 (pure-Rust SLOW5/BLOW5 plan).
- pod5 FAST5 converter: <https://github.com/nanoporetech/pod5-file-format/blob/master/python/pod5/src/pod5/tools/pod5_convert_from_fast5.py>
