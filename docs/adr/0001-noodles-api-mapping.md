# ADR 0001: Map noodles I/O conventions onto POD5

- Status: Proposed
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

Deviation: there is no `read_header` step. The footer must be read to locate
anything, so reading it lazily would only add a failure mode.

### 4. Iterating records

| noodles | somen-pod5 |
|---|---|
| `reader.records()` -> `impl Iterator<Item = io::Result<Record>>` | `reader.reads()` -> `impl Iterator<Item = io::Result<read::Record>>` |
| | `reader.header().run_infos()` (owned, already loaded) |
| | `reader.signal_rows()` (raw signal table, mainly for tooling) |

- Records are zero-copy views that keep their record batch alive through the
  existing ref-counted batch handles. Iteration stays batch-ordered and keeps
  the prefetch hints.
- Buffer reuse: noodles offers `read_record(&mut record)` to avoid a heap
  allocation for every record. POD5 read records are already
  allocation-free views, so copying that method would add nothing. The
  allocation that matters is decoded signal, so reuse goes there:
  `record.read_signal(&mut Vec<i16>) -> io::Result<usize>`, together with
  `record.signal() -> io::Result<Vec<i16>>` for convenience.

### 5. Lazy and owned records

- `read::Record` is lazy. Each field accessor decodes on demand and returns
  `io::Result<T>` (or `io::Result<Option<T>>` for nullable columns), in the
  same way lazy fields in `bam::Record` are fallible.
- `read::RecordBuf` and `run_info::RecordBuf` are owned, with public fields
  and builders, and `TryFrom<&Record>`. They are what users edit and what the
  writer accepts (somen-jfl).

### 6. Errors

Public I/O entry points (`build_from_path`, iterators, record accessors,
`Writer` methods) return `std::io::Result`, as in noodles.

- Decoding and validation failures map to `io::ErrorKind::InvalidData`.
  They wrap the existing typed errors (`SchemaError`, `ReadError`,
  `DecoderError`, and so on), which stay public so callers can downcast.
- Every public error type must be `Send + Sync + 'static` and implement
  `Display` and `Error`.

### 7. Query by read id

noodles: `reader.query(&header, &index, &region)` with a separately loaded
index.

somen-pod5:

```rust
let index = reader.build_index()?;
for result in reader.query(&index, &ids)? { ... }
```

- `read::Index` maps read-id UUIDs to row indexes (somen-eel).
- Deviation: results come back in file order, not input order, so that
  batches are visited once. Callers that need input order can sort.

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
- Open question for somen-j6i: whether table data is buffered in memory or
  spilled to temporary files before the container is assembled, since the
  reference writer also stages tables separately.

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
- include a before/after benchmark of full-file iteration with signal
  decode on the real fixtures;
- show no regression beyond noise.

## Consequences

- Nagashi builds against the noodles-style surface (`Reader`, `Header`,
  `read::Record`, `RecordBuf`, `Writer`) and never against tables or batches.
- Backend consumers enable the `backend` feature and accept a less stable
  API.
- Implementation issues: module layout, iteration, header, errors,
  concurrency default, query, owned records (somen-jfl), examples (somen-39r),
  writer (somen-j6i).
