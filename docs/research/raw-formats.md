# Raw nanopore signal formats: research notes

Status: research, December 2026. Feeds [ADR 0002](../adr/0002-raw-format-crates.md)
and the bd epic `somen-ikx`.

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

- *Multi-read* (MinKNOW 18.x onwards, up to 4000 reads per file): one
  `read_<uuid>` group per read at the root, each with `Raw` (read attributes
  and the `Signal` int16 dataset), `channel_id` (calibration), and
  run-wide `context_tags` and `tracking_id` groups that are usually hard
  links to the first read's groups.
- *Single-read* (older): `Raw/Reads/Read_<n>/Signal` plus
  `UniqueGlobalKey/{channel_id,context_tags,tracking_id}`.
- Either may carry `Analyses/` (basecalls, events). Out of scope.

See `somen-fast5/src/layout.rs` for the paths and attribute names.

**Compression.** `Signal` is a chunked dataset with either gzip (HDF5
filter 1) or VBZ (registered filter 32020, parameters
`0,0,2,1,1` = version, padding, 2-byte integers, zig-zag on, zstd level 1).
VBZ in FAST5 is the same codec as POD5's, so somen's existing VBZ decoder
applies once the HDF5 layer hands over the raw chunk bytes.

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
Genome Research 2025). slow5lib 1.3.x is current. Used by Buttery-eel,
f5c, Sigfish and others, and by ENA submissions.

**Structure.** A header then one record per read. SLOW5 is TSV text, BLOW5
its binary equivalent (the SAM/BAM relationship).

- Header: `#slow5_version`, `#num_read_groups`, then `@attribute` lines with
  one column per read group (run). Read groups play the role of POD5 run
  info.
- Record primary fields: `read_id`, `read_group`, `digitisation`, `offset`,
  `range`, `sampling_rate`, `len_raw_signal`, `raw_signal`.
- Auxiliary fields, declared by `#type` and `#name` header lines: commonly
  `channel_number` (string), `median_before`, `read_number`, `start_mux`,
  `start_time`, `end_reason` (enum), plus anything else.
- BLOW5 binary layout: a fixed 68-byte prefix (magic `BLOW5\x01`, version,
  record compression byte, read group count, signal compression byte,
  padding, header text length), the header text, length-prefixed records,
  and the end marker `5WOLB`. Little-endian throughout. Implemented in
  `somen-slow5/src/header.rs`.
- Random access via a separate `<file>.idx` (read id to offset and size).

**Compression.** Two layers. The signal is encoded first (`none`, `svb-zd`,
or `ex-zd` from slow5lib 1.3), then the whole record is compressed (`none`,
`zlib`, `zstd`). The default is zlib + svb-zd. zstd + svb-zd is close to
ONT's VBZ but **not byte-compatible**: BLOW5 svb-zd uses 32-bit "classic"
StreamVByte after widening to i32, VBZ uses 16-bit StreamVByte. A VBZ decoder
cannot read svb-zd, so converting BLOW5 to POD5 must decode and re-encode
the signal. ex-zd can be applied after lossy bit reduction. somen should
read it but not offer the lossy mode.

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

## Field mapping to POD5

To verify against `pod5 convert fast5` / `pod5 convert from_fast5` and
slow5tools `s2f`/`f2s` during the spikes.

| POD5 | FAST5 | SLOW5 / BLOW5 |
| --- | --- | --- |
| read `read_id` | `Raw.read_id` | `read_id` |
| read `read_number` | `Raw.read_number` | aux `read_number` |
| read `start_sample` | `Raw.start_time` (samples) | aux `start_time` |
| read `num_samples` | `Raw.duration` | `len_raw_signal` |
| read `channel` | `channel_id.channel_number` (string) | aux `channel_number` (string) |
| read `well` | `Raw.start_mux` | aux `start_mux` |
| read `median_before` | `Raw.median_before` | aux `median_before` |
| read `end_reason` | `Raw.end_reason` (enum, newer files) | aux `end_reason` (enum) |
| read `calibration_offset` | `channel_id.offset` | `offset` |
| read `calibration_scale` | `channel_id.range / digitisation` | `range / digitisation` |
| run info `sample_rate` | `channel_id.sampling_rate` (float) | `sampling_rate` (double) |
| run info `adc_max - adc_min + 1` | `channel_id.digitisation` | `digitisation` |
| run info `acquisition_id` | `tracking_id.run_id` | header `@run_id` |
| run info `acquisition_start_time` | `tracking_id.exp_start_time` (ISO 8601) | header `@exp_start_time` |
| run info `flow_cell_id`, `sample_id`, `protocol_run_id`, ... | `tracking_id.*` | header `@*` |
| run info `context_tags`, `tracking_id` maps | groups of the same name | header `@*` attributes |

Points to watch:

- **Types.** `sampling_rate` is float/double in FAST5 and SLOW5 but `u16` in
  POD5, and `channel_number` is a string where POD5 has `u16`. Conversion
  must check that values fit and fail clearly otherwise.
- **Calibration.** FAST5 and SLOW5 store `digitisation`, `offset` and
  `range`; POD5 stores `offset` and `scale = range / digitisation`.
  `somen_core::Calibration` handles both.
- **Run info.** FAST5 repeats run metadata per read (hard links in practice).
  SLOW5 has one column per read group. Both collapse to POD5 run info keyed
  by `run_id`.
- **Missing fields.** Older FAST5 lacks `end_reason`. POD5 fields with no
  source (`predicted_scaling`, `num_minknow_events`, `tracked_scaling`) stay
  at their defaults, as pod5 convert does.

## Test data

- BLOW5/SLOW5: slow5tools can generate files in each compression mode from
  POD5 or FAST5 input. Commit small fixtures (a few reads) for each
  combination, plus a checksum manifest.
- FAST5: real MinKNOW multi-read files with VBZ and gzip, and a single-read
  file. The pod5 Python package can write FAST5 from POD5 (`pod5 convert
  to_fast5`), but that needs the VBZ HDF5 plugin. Generate fixtures outside
  the repo and commit only small files.
- Round-trip checks: POD5 to BLOW5 to POD5 and FAST5 to POD5, compared
  field by field with the reference tools. The `tests/compat` harness in
  somen-pod5 is the pattern.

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
