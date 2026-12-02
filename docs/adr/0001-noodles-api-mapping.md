# ADR 0001: Map noodles I/O conventions onto POD5

- Status: Accepted (2026-12-02)
- Issue: somen-cbc.1 (epic somen-cbc)

## Context

Somen started as a noodles fork. The noodles format crates are gone
(commit 1955941), but we want `somen-pod5` to feel like a noodles crate so
that users of `noodles-bam` or `noodles-fastq` can read POD5 without learning
a new style.

POD5 differs from the formats noodles handles:

- The footer, which holds the table offsets, sits at the end of the file.
- The data is three Arrow IPC tables (run info, reads, signal) inside one
  container. Access is by record batch, not as a byte stream.
- Fast access depends on memory mapping, random access by row, prefetch
  hints, and decoding VBZ signal on demand.

Rule for every decision below: follow noodles unless doing so costs POD5
functionality or measurable performance. Each deviation says why.

## Decisions

### 1. Module layout and naming

Follow the noodles layout:

| noodles | somen-pod5 |
|---|---|
| `bam::io::Reader` | `somen_pod5::io::Reader` (re-exported as `somen_pod5::Reader`) |
| `bam::io::reader::Builder` | `somen_pod5::io::reader::Builder` |
| `bam::io::Writer` | `somen_pod5::io::Writer` |
| `sam::Header` | `somen_pod5::Header` |
| `bam::Record` (lazy view) | `somen_pod5::read::Record`, `run_info::Record`, `signal::Record` |
| `sam::alignment::RecordBuf` (owned) | `read::RecordBuf`, `run_info::RecordBuf` |

- Stuttering paths such as `record::record::read::ReadRecord` go away.
  `ReaderBuilder` becomes `io::reader::Builder`.
- Tables, batches, contexts, reference models and ref trackers are not part of
  the default public API. They stay available behind the existing `backend`
  feature.
- `*Contract` traits are needed only for generic backend code, so they also
  move behind `backend`.

### 2. Opening a file

```rust
use somen_pod5 as pod5;

let reader = pod5::io::reader::Builder::default().build_from_path("in.pod5")?;
```

Deviation: noodles readers wrap any `R: Read`. A POD5 reader is not generic
over its source. It memory-maps a file because the footer is at the end and
batches are read randomly. A `Read + Seek` fallback that buffers the file in
memory may come later. It is not part of the first API.

The builder keeps the POD5 tuning knobs (`page_size`, `hint_threshold`,
`hint_lookahead`), in the same way noodles builders carry options.

### 3. Header

noodles: `let header = reader.read_header()?;` must be called before reading
records.

somen-pod5: the footer and the run-info table are parsed when the file is
opened, and `reader.header()` returns `&Header`.

- `Header` holds `file_identifier`, `software`, `pod5_version`, and run-info
  records keyed by `acquisition_id`.
- Run-info tables are small (one row per acquisition), so keeping owned copies
  is cheap. This also solves per-read run-info lookup (somen-x2i).
- This mirrors SAM `@RG` read groups in `sam::Header`: acquisition metadata
  that each record references by key. A corrupt run-info table fails the
  open, since reads cannot be interpreted without calibration and sample
  rate.

Deviation: there is no `read_header` step. The footer must be read to locate
anything, so reading it lazily would only add a failure mode.

### 4. Iterating records

| noodles | somen-pod5 |
|---|---|
| `reader.records()` -> `impl Iterator<Item = io::Result<Record>>` | `reader.reads()` -> `impl Iterator<Item = Result<read::Record, _>>` |
| | `reader.header().run_infos()` (owned, already loaded) |
| | `reader.signal_rows()` (raw signal table, mainly for tooling) |

- Records are zero-copy views that keep their record batch alive through the
  existing ref-counted batch handles. Iteration stays batch-ordered and keeps
  the prefetch hints.
- Buffer reuse: noodles offers `read_record(&mut record)` to avoid a heap
  allocation for every record. POD5 read records are already
  allocation-free views, so copying that method would add nothing. The
  allocation that matters is decoded signal, so reuse goes there:
  `record.read_signal(&mut Vec<i16>) -> Result<usize, _>` for streaming
  callers. Signal rows already cache their decoded samples and return
  `&[i16]` from `signal()` (somen-9an).

### 5. Lazy and owned records

- `read::Record` is lazy. Each field accessor decodes on demand and returns
  `Result<T, _>` (or `Result<Option<T>, _>` for nullable columns), in the
  same way lazy fields in `bam::Record` are fallible.
- `read::RecordBuf` and `run_info::RecordBuf` are owned, with public fields
  and builders, and `TryFrom<&Record>`. They are what users edit and what the
  writer accepts (somen-jfl).

### 6. Errors

Decision (maintainer, 2026-12-02): public APIs return typed `Result`s, not
`std::io::Result`.

- Each entry point returns its own error type, for example
  `Result<Reader, OpenError>` and `Result<u16, read::record::Error>`.
  Callers can match on variants without downcasting.
- Every public error type is `Send + Sync + 'static`, implements `Display`
  and `Error`, and exposes its cause through `Error::source`.
- Every public error type implements `From<E> for std::io::Error` (kind
  `InvalidData`, or the original kind for I/O failures), so `?` still works
  in functions returning `io::Result`, as in noodles-based code.

Deviation: noodles uses `io::Result` almost everywhere. POD5 failures are
mostly schema, Arrow and codec errors rather than I/O, and typed errors keep
that detail visible without downcasting.

### 7. Query by read id

noodles: `reader.query(&header, &index, &region)` with a separately loaded
index.

somen-pod5:

```rust
let index = reader.build_index()?;
for result in reader.query(&index, &ids)? { ... }
```

- `read::Index` maps read-id UUIDs to row indexes (somen-eel).
- Results come back in file order, not input order, so each batch is decoded
  once. Input order would revisit batches (the cost measured in somen-8ze) or
  buffer every result. noodles region queries are also file-ordered.
- The query reports ids that were not found, so callers can warn or fail.
- An input-ordered `query_ordered()` is deferred until a caller needs it.

### 8. Writer

Follow the noodles writer shape:

```rust
let mut writer = pod5::io::Writer::new(file);
writer.write_header(&header)?;
writer.write_record(&record_buf)?;
writer.finish()?;
```

- `finish` writes the footer. Dropping the writer without calling `finish`
  leaves an invalid file, so `finish` must be explicit. This matches
  `bgzf::Writer::finish`.
- Signal is VBZ-encoded and chunked inside `write_record`. A fast path accepts
  already-compressed chunks copied from a reader (somen-j6i.5).
- Layout strategy: signal batches are written straight to the output as
  they fill, so signal (nearly all of the file) is written once. Read and
  run-info batches are held in memory and spill to a temporary file once
  they pass a configurable size limit. `finish` appends those tables and the
  footer. Only `W: Write` is needed, so stdout and pipes work.
- The writer builder sets the temporary directory and the in-memory limit.
- Rejected: everything in memory (fails on large runs) and everything in
  temporary files (writes the signal twice).

### 8a. Updating metadata

Requirement (maintainer, 2026-12-02): writing must support updating
metadata, not only copying or creating files.

Edit flow, as in noodles (read a record into a `RecordBuf`, change fields,
write it):

```rust
let mut header = reader.header().clone();
header.run_infos_mut()[0].sample_id = Some("S1".into());

let mut writer = pod5::io::Writer::new(output);
writer.write_header(&header)?;
for result in reader.reads() {
    let record = result?;
    let mut buf = pod5::read::RecordBuf::try_from(&record)?;
    buf.end_reason = Some("signal_positive".into());
    writer.copy_record(&buf, &record)?; // metadata from buf, signal copied
}
writer.finish()?;
```

- `read::RecordBuf` and `run_info::RecordBuf` hold metadata only. Signal is
  passed separately so that editing metadata never decodes or re-encodes it:
  - `write_record(&buf, &samples)` encodes new signal;
  - `copy_record(&buf, &source)` copies the source's compressed chunks
    unchanged and takes every metadata field from `buf`.
- `Header` is `Clone` and editable (`run_infos_mut`). The writer sets a new
  `file_identifier` and records itself as `software` unless the caller
  overrides them, as the reference writer does for new files.
- The writer validates edits before writing: each read's `run_info` must name
  an acquisition id in the header, read ids must be unique, and dictionary
  fields (`end_reason`, `pore_type`) must be values the schema allows.
- POD5 files are never modified in place. Tools write a new file and replace
  the original atomically (Nagashi does this for `edit` commands).

### 9. Concurrency mode

`Reader<M: ConcurrencyMode = Local>`.

- The single-threaded default uses `Rc` and plain cells, with no atomic
  overhead.
- `Builder::default().concurrent().build_from_path(..)` returns
  `Reader<Atomic>`, whose records are `Send` for use with rayon or worker
  pools.
- noodles has no equivalent. This is a POD5 addition, kept out of the
  signatures for the default case.

### 10. Out of scope

- Async I/O (the noodles `async` feature): reads from a memory map do not
  block in a way async helps with.
- Feature-gated re-exports of other formats.

## Performance guard

Each restructuring PR under somen-cbc must:

- keep zero-copy record access and batch-ordered iteration;
- include a before/after run of `benches/reader.rs` on a large file from
  `benches/generate_large.py` (see `benches/README.md`);
- show no regression beyond noise.

## Consequences

- Nagashi builds against the noodles-style surface (`Reader`, `Header`,
  `read::Record`, `RecordBuf`, `Writer`) and never against tables or batches.
- Backend consumers enable the `backend` feature and accept a less stable
  API.
- Implementation issues: module layout, iteration, header, errors,
  concurrency default, query, owned records (somen-jfl), examples (somen-39r),
  writer (somen-j6i).
