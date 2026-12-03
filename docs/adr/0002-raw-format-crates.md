# ADR 0002: Crates and dependencies for FAST5 and SLOW5/BLOW5

- Status: Proposed (2026-12-03)
- Issue: somen-ikx.1 (epic somen-ikx)
- Research: [docs/research/raw-formats.md](../research/raw-formats.md)

## Context

Users hold raw nanopore signal in three formats: POD5 (current), FAST5
(retired by ONT but widely archived) and SLOW5/BLOW5 (an active community
format). Nagashi should inspect all three and convert them to POD5, and
POD5 to BLOW5. somen has only `somen-pod5`.

The research note covers each format. The facts that drive this decision:

- FAST5 is HDF5. The only mature HDF5 library is C (libhdf5), and FAST5
  signal usually needs ONT's VBZ HDF5 plugin as well. Pure-Rust HDF5
  readers now exist, and `hdf5-reader` accepts custom filters.
- BLOW5's svb-zd codec is not byte-compatible with POD5's VBZ (32-bit versus
  16-bit StreamVByte), so it needs its own codec. The pure-Rust `svb` crate
  claims wire-compatible VBZ, svb-zd and ex-zd with SIMD.
- ONT no longer writes or reads FAST5, so writing FAST5 serves nobody.

ADR 0001's rule still applies: follow noodles unless it costs functionality
or measurable performance.

## Decision

### 1. One crate per format, plus a shared core

Like noodles (`noodles-core`, `noodles-bam`, `noodles-sam`, ...):

| Crate | Role |
| --- | --- |
| `somen-core` | Format detection from magic bytes (`Format`), calibration (`Calibration`). No dependencies. |
| `somen-pod5` | POD5 read and write (unchanged). |
| `somen-slow5` | SLOW5 and BLOW5 read, then write. |
| `somen-fast5` | FAST5 read only. |
| `somen` (later, somen-ikx.12) | Umbrella crate re-exporting the others behind `pod5`, `slow5`, `fast5` features. |

Why separate crates: each format brings different heavy dependencies
(Arrow, HDF5, zlib), and most users need one. Separate crates keep
compile times and audits per format, as noodles does.

Format crates do not depend on each other. Conversion between formats lives
in Nagashi, which maps fields using the table in the research note.
`somen-core` holds only what all formats need.

### 2. Pure Rust, no C libraries

No libhdf5 and no slow5lib bindings. Why:

- static (musl) release binaries for Nagashi, which HPC users need;
- no plugin path setup for VBZ in HDF5;
- one toolchain for CI and contributors.

The cost is that a pure-Rust HDF5 reader is less mature than libhdf5. The
FAST5 spike measures that risk on real files before we commit to it.

### 3. FAST5: read-only, on `hdf5-reader`, pending a spike

`somen-fast5` reads multi-read and single-read FAST5 with gzip or VBZ
signal. It registers somen's VBZ decoder as HDF5 filter 32020 through
`hdf5-reader`'s `FilterRegistry`. If the spike (somen-ikx.9) finds gaps,
fall back to `rust-hdf5` and its `read_chunk_raw`, decoding in somen. Both
are pure Rust.

No FAST5 writer.

### 4. SLOW5/BLOW5: own reader and writer, codec source decided by a spike

`somen-slow5` follows the somen-pod5 API: `io::reader::Builder`, `Reader`
with `records()` and `query()` (through `.idx`), typed errors that convert
to `io::Error`, and `RecordBuf` for writing.

For svb-zd and ex-zd, spike (somen-ikx.4):

- Prefer the `svb` crate if it decodes slow5tools output byte for byte and is
  at least as fast as a direct port of slow5lib's codec. If it also matches
  somen's VBZ output and is faster, it becomes the candidate for POD5 SIMD
  decoding (somen-8qt), so the two formats share one codec dependency.
- Otherwise port the codecs from slow5lib (MIT) into `somen-slow5`.

Not chosen: building on the pure-Rust `slow5lib` crate (v0.1.0). It is
promising, but new, and has its own API style. Revisit when it matures.

### 5. Format detection by content

`somen_core::Format::detect` uses magic bytes (POD5 signature, `BLOW5\x01`,
`#slow5_version`, HDF5 signature). File extensions are only a fallback
guess. Nagashi uses detection to name the actual format when given a file
it cannot read yet, and later to dispatch commands.

## Consequences

- Workspace grows to four crates. `somen-slow5` and `somen-fast5` are
  scaffolds until their epics land. They are `publish = false` until then.
- Nagashi gains `convert` subcommands per direction (fast5 to pod5,
  blow5 to pod5, pod5 to blow5) on top of these crates.
- Conformance depends on fixtures from the reference tools (slow5tools,
  pod5 convert). Fixture generation is part of each epic.
- If both pure-Rust HDF5 options fail the spike, revisit decision 2 for
  FAST5 only, as an optional `hdf5-sys` feature.
