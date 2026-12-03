# ADR 0003: A shared read trait in somen-core

- Status: Accepted (2026-12-03)
- Issue: somen-ikx.18 (epic somen-ikx); also somen-ikx.13 (`EndReason`)
- Related: [ADR 0001](0001-noodles-api-mapping.md), [ADR 0002](0002-raw-format-crates.md)

## Context

ADR 0002 gives each format its own crate and record type. Nagashi lists,
summarizes and converts reads from POD5, SLOW5/BLOW5 and later FAST5.
Without a shared abstraction it needs one code path per format for every
command, and each new format multiplies them.

noodles solves the same problem for SAM, BAM and CRAM with
`noodles_sam::alignment::Record`, a trait that every format's record
implements, while each crate keeps its own concrete record type.

## Decision

`somen-core` defines `read::Record`, implemented by `somen_pod5::read::Record`
and `somen_slow5::Record` (and `somen-fast5` when it resumes):

- Accessors return `io::Result`, since records decode lazily, as in noodles.
- Field names and types are POD5's. Wider types are narrowed (SLOW5 doubles
  to `f32`), and fields a format lacks are `None`. The concrete record types
  keep the exact stored values for callers who need them.
- `read_id` returns `somen_core::ReadId` (moved from somen-pod5, which
  re-exports it). Non-UUID SLOW5 ids are an error through the trait.
- `end_reason` returns the stored label. `somen_core::EndReason` maps labels
  from any format by name (`partial` becomes `unknown`), never by number.
- `read_signal(&mut Vec<i16>)` replaces the buffer, like somen-pod5's.
- The trait is object safe, so `&dyn Record` works for mixed inputs.

Run metadata stays format-specific. SLOW5 read groups map to POD5 run info
in Nagashi, which owns conversions (ADR 0002).

## Consequences

- Nagashi writes `view`, `reads`, `signal` and BLOW5-to-POD5 conversion once
  against the trait.
- Generic code pays one virtual call per field when it uses `dyn Record`.
  Monomorphised generic code pays nothing.
- Adding a field to the trait is a breaking change for implementors. Fields
  are added only when at least POD5 has them.
