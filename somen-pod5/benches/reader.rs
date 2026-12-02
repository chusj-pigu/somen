//! Baseline benchmarks for the ADR 0001 performance guard.
//!
//! Uses the small real fixture by default. Set `SOMEN_BENCH_POD5` to a large
//! file (see `benches/generate_large.py`) for meaningful throughput numbers.

use std::{
    hint::black_box,
    path::{Path, PathBuf},
};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use somen_pod5::io::reader::Builder;

fn input() -> PathBuf {
    std::env::var_os("SOMEN_BENCH_POD5")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/real-vbz.pod5")
        })
}

fn bench_reader(c: &mut Criterion) {
    let path = input();
    let bytes = std::fs::metadata(&path).unwrap().len();
    let mut group = c.benchmark_group("reader");
    group.throughput(Throughput::Bytes(bytes));
    group.sample_size(10);

    group.bench_function("open", |b| {
        b.iter(|| black_box(Builder::default().build_from_path(&path).unwrap()))
    });

    group.bench_function("iterate_reads_fields", |b| {
        let reader = Builder::default().build_from_path(&path).unwrap();
        b.iter(|| {
            let mut acc = 0u64;
            for read in reader.reads() {
                let read = read.unwrap();
                acc = acc
                    .wrapping_add(u64::from(read.channel().unwrap()))
                    .wrapping_add(read.num_samples().unwrap())
                    .wrapping_add(read.read_id().unwrap().as_bytes()[0] as u64);
            }
            black_box(acc)
        })
    });

    group.bench_function("iterate_signal_rows_decode", |b| {
        let reader = Builder::default().build_from_path(&path).unwrap();
        b.iter(|| {
            let mut acc = 0i64;
            for row in reader.signal_rows() {
                let row = row.unwrap();
                let signal = row.signal().unwrap();
                acc = acc.wrapping_add(signal.iter().map(|&s| i64::from(s)).sum::<i64>());
            }
            black_box(acc)
        })
    });

    group.bench_function("build_index", |b| {
        let reader = Builder::default().build_from_path(&path).unwrap();
        b.iter(|| black_box(reader.build_index().unwrap().len()))
    });

    group.bench_function("query_every_7th_read_reversed", |b| {
        let reader = Builder::default().build_from_path(&path).unwrap();
        let index = reader.build_index().unwrap();
        let mut ids: Vec<somen_pod5::read::ReadId> = reader
            .reads()
            .step_by(7)
            .map(|r| somen_pod5::read::ReadId(*r.unwrap().read_id().unwrap().as_bytes()))
            .collect();
        ids.reverse();
        b.iter(|| {
            let mut acc = 0u64;
            for record in reader.query(&index, ids.iter().copied()) {
                acc = acc.wrapping_add(u64::from(record.unwrap().channel().unwrap()));
            }
            black_box(acc)
        })
    });

    group.finish();
}

criterion_group!(benches, bench_reader);
criterion_main!(benches);
