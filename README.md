# somen

[![CI status](https://github.com/chusj-pigu/somen/actions/workflows/ci.yml/badge.svg)](https://github.com/chusj-pigu/somen/actions/workflows/ci.yml)

**somen** is a Rust library for reading and writing [POD5] files, the
Oxford Nanopore raw signal format. Its API follows the reader and writer
conventions of [noodles] where they fit POD5's memory-mapped, Arrow-based
layout.

The crate lives in [`somen-pod5`](somen-pod5). The command-line tool built on
it is [nagashi].

somen's API is still considered experimental. Some read and signal codec
operations are not yet implemented, so do not rely on it for production POD5
processing yet. Signal decoding uses a scalar implementation (SIMD is planned),
and Arrow IPC body compression is currently rejected (this is separate from
POD5's VBZ signal compression).

## Building

`somen-pod5` generates its footer bindings with the FlatBuffers compiler, so
`flatc` 25.12.19 (matching the `flatbuffers` dependency) must be on `PATH`
when building. Install it from the [FlatBuffers releases]. The Jbox image
(`.jbox/Dockerfile`) and CI install the same version.

```sh
cargo test -p somen-pod5
```

## License

somen began as a fork of noodles and keeps its MIT license. See
[LICENSE.txt](LICENSE.txt).

[FlatBuffers releases]: https://github.com/google/flatbuffers/releases/tag/v25.12.19
[POD5]: https://github.com/nanoporetech/pod5-file-format
[noodles]: https://github.com/zaeleus/noodles
[nagashi]: https://github.com/chusj-pigu/nagashi
