# Changelog

## Unreleased

### Removed

- The `simd-auto` (previously default), `simd-avx2`, `simd-ssse3`, and
  `simd-neon` features. They never enabled SIMD code; signal decoding always
  used the scalar SVB16 path. SIMD acceleration is tracked as future work and
  will return with features that change behaviour and have equivalence tests.

### Changed

- VBZ signal decoding now matches libzstd `ZSTD_decompress` as used by pod5:
  concatenated Zstandard frames are decoded and joined, skippable frames are
  ignored, and other trailing bytes are rejected with the new
  `VendorError::TrailingData`. Total decompressed size remains bounded by the
  signal sample count.
