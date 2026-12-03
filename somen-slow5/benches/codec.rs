//! Codec benchmarks from the somen-ikx.4 spike: somen's decode path
//! (`codec_api`) against the `svb` crate's 3-pass and fused SIMD svb-zd
//! decoders, ex-zd through `svb`, and zstd record decompression through
//! libzstd (`zstd`) with and without context reuse and pure-Rust `ruzstd`.
//! Results are in `docs/research/raw-formats.md`.
//!
//! Run with `cargo bench -p somen-slow5 --bench codec`.

// criterion_group! generates an undocumented public function.
#![allow(missing_docs)]

use std::{hint::black_box, io::Read};

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use somen_slow5::codec;
use somen_slow5::{RecordCompression, SignalCompression};

/// Nanopore-like signal: piecewise-constant levels with Gaussian-ish noise,
/// from a fixed LCG so runs are comparable.
fn signal(n: usize) -> Vec<i16> {
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as u32
    };
    let mut level = 500i32;
    (0..n)
        .map(|i| {
            if i % 9 == 0 {
                level = 350 + (next() % 400) as i32;
            }
            let noise: i32 = (0..4).map(|_| (next() % 13) as i32 - 6).sum();
            (level + noise) as i16
        })
        .collect()
}

fn svb_zd_payload(samples: &[i16]) -> Vec<u8> {
    let mut payload = (samples.len() as u32).to_le_bytes().to_vec();
    payload.extend(svb::encode_svbzd(samples));
    payload
}

fn bench_signal(c: &mut Criterion) {
    let mut group = c.benchmark_group("signal_decode");
    for n in [4_000usize, 50_000, 400_000] {
        let samples = signal(n);
        let svb_zd_bytes = svb::encode_svbzd(&samples);
        let svb_zd_full = svb_zd_payload(&samples);
        let ex_zd = svb::encode_exzd(&samples);
        group.throughput(Throughput::Elements(n as u64));
        let mut out = Vec::with_capacity(n);

        group.bench_with_input(BenchmarkId::new("svb_zd/svb_3pass", n), &n, |b, &n| {
            b.iter(|| {
                out.clear();
                svb::decode_svbzd_into(black_box(&svb_zd_bytes), n, &mut out).unwrap();
            })
        });
        group.bench_with_input(BenchmarkId::new("svb_zd/svb_fused", n), &n, |b, &n| {
            b.iter(|| {
                out.clear();
                svb::decode_svbzd_fused_into(black_box(&svb_zd_bytes), n, &mut out).unwrap();
            })
        });
        group.bench_with_input(BenchmarkId::new("svb_zd/codec_api", n), &n, |b, _| {
            b.iter(|| {
                out.clear();
                codec::decode_signal(SignalCompression::SvbZd, black_box(&svb_zd_full), &mut out)
                    .unwrap();
            })
        });
        group.bench_with_input(BenchmarkId::new("ex_zd/svb", n), &n, |b, _| {
            b.iter(|| {
                out.clear();
                svb::decode_exzd_into(black_box(&ex_zd), &mut out).unwrap();
            })
        });
        group.bench_with_input(BenchmarkId::new("ex_zd/svb_fused", n), &n, |b, _| {
            b.iter(|| {
                out.clear();
                svb::decode_exzd_fused_into(black_box(&ex_zd), &mut out).unwrap();
            })
        });
    }
    group.finish();
}

fn bench_record(c: &mut Criterion) {
    let mut group = c.benchmark_group("record_zstd");
    for n in [4_000usize, 50_000] {
        // A record body is mostly signal, so compress the svb-zd payload as
        // slow5tools does with `-c zstd -s svb-zd`.
        let raw = svb_zd_payload(&signal(n));
        let stored = zstd::bulk::compress(&raw, 1).unwrap();
        group.throughput(Throughput::Bytes(raw.len() as u64));
        let mut out = Vec::with_capacity(raw.len());

        group.bench_with_input(BenchmarkId::new("codec_api", n), &n, |b, _| {
            b.iter(|| {
                codec::decompress_record(RecordCompression::Zstd, black_box(&stored), &mut out)
                    .unwrap();
            })
        });
        group.bench_with_input(BenchmarkId::new("zstd_copy_decode", n), &n, |b, _| {
            b.iter(|| {
                out.clear();
                zstd::stream::copy_decode(black_box(&stored[..]), &mut out).unwrap();
            })
        });
        let mut dctx = zstd::bulk::Decompressor::new().unwrap();
        group.bench_with_input(BenchmarkId::new("zstd_reused_ctx", n), &n, |b, _| {
            b.iter(|| {
                out.clear();
                dctx.decompress_to_buffer(black_box(&stored), &mut out)
                    .unwrap();
            })
        });
        group.bench_with_input(BenchmarkId::new("ruzstd", n), &n, |b, _| {
            b.iter(|| {
                out.clear();
                ruzstd::decoding::StreamingDecoder::new(black_box(&stored[..]))
                    .unwrap()
                    .read_to_end(&mut out)
                    .unwrap();
            })
        });
    }
    group.finish();
}

/// Record compression at slow5lib's default zstd level (1), for the writer
/// and for comparing zstd backends (`--features rust-zstd`).
fn bench_record_compress(c: &mut Criterion) {
    let mut group = c.benchmark_group("record_zstd_compress");
    for n in [4_000usize, 50_000] {
        let raw = svb_zd_payload(&signal(n));
        group.throughput(Throughput::Bytes(raw.len() as u64));
        let mut cctx = zstd::bulk::Compressor::new(1).unwrap();
        group.bench_with_input(BenchmarkId::new("zstd_reused_ctx", n), &n, |b, _| {
            b.iter(|| cctx.compress(black_box(&raw)).unwrap())
        });
    }
    group.finish();
}

criterion_group!(benches, bench_signal, bench_record, bench_record_compress);
criterion_main!(benches);
