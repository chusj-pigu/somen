//! The `.idx` index and `Reader::query` against slow5tools 1.5.0 output.
//! Each fixture has a `.idx` written by `slow5tools index`
//! (tests/fixtures/generate.sh).

use std::{collections::BTreeSet, io::Cursor, path::PathBuf};

use somen_slow5::{
    IndexError, ReadError,
    index::{self, Entry, Index},
    io::reader::Builder,
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

const FILES: [&str; 10] = [
    "none-none.blow5",
    "none-svb-zd.blow5",
    "none-ex-zd.blow5",
    "zlib-none.blow5",
    "zlib-svb-zd.blow5",
    "zlib-ex-zd.blow5",
    "zstd-none.blow5",
    "zstd-svb-zd.blow5",
    "zstd-ex-zd.blow5",
    "reads.slow5",
];

fn ids_in_file_order(name: &str) -> Vec<String> {
    let mut reader = Builder.build_from_path(fixture(name)).unwrap();
    reader
        .records()
        .map(|r| r.unwrap().read_id().to_owned())
        .collect()
}

#[test]
fn built_index_is_byte_identical_to_slow5tools() {
    for name in FILES {
        let path = fixture(name);
        let reference = std::fs::read(index::path_for(&path)).unwrap();
        let mut reader = Builder.build_from_path(&path).unwrap();
        let built = reader.build_index().unwrap();
        let mut ours = Vec::new();
        built.write(&mut ours).unwrap();
        assert_eq!(ours, reference, "{name}");

        let read = index::fs::read(index::path_for(&path)).unwrap();
        assert_eq!(read, built, "{name}");
        assert_eq!(read.version(), [0, 2, 0]);
        assert_eq!(
            read.entries()
                .iter()
                .map(|e| e.read_id().to_owned())
                .collect::<Vec<_>>(),
            ids_in_file_order(name),
            "{name}"
        );
    }
}

/// Deterministic pseudo-random subsets, so failures reproduce.
fn subsets(ids: &[String]) -> Vec<Vec<String>> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut out = vec![
        Vec::new(),
        ids.to_vec(),
        ids.iter().rev().cloned().collect(),
    ];
    for _ in 0..20 {
        let mut pick = Vec::new();
        for id in ids {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            if state >> 62 == 0 {
                pick.push(id.clone());
            }
        }
        pick.reverse();
        out.push(pick);
    }
    out
}

#[test]
fn query_matches_a_filtered_scan() {
    for name in FILES {
        let path = fixture(name);
        let all = ids_in_file_order(name);
        let index = index::fs::read(index::path_for(&path)).unwrap();
        let mut reader = Builder.build_from_path(&path).unwrap();
        let scanned: Vec<_> = reader.records().map(Result::unwrap).collect();

        for mut ids in subsets(&all) {
            // Unknown ids and duplicates.
            ids.push("not-a-read".into());
            ids.push("also-missing".into());
            if let Some(first) = ids.first().cloned() {
                ids.push(first);
            }
            let wanted: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
            let expected: Vec<_> = scanned
                .iter()
                .filter(|r| wanted.contains(r.read_id()))
                .collect();

            let mut query = reader.query(&index, &ids);
            let missing = query.missing().to_vec();
            let got: Vec<_> = (&mut query).map(Result::unwrap).collect();
            assert_eq!(missing, ["also-missing", "not-a-read"], "{name}");
            assert_eq!(got.len(), expected.len(), "{name}");
            for (got, want) in got.iter().zip(&expected) {
                assert_eq!(got.read_id(), want.read_id(), "{name}");
                assert_eq!(got.signal().unwrap(), want.signal().unwrap(), "{name}");
                assert_eq!(got.aux_values(), want.aux_values(), "{name}");
            }
        }

        // After a query the reader continues after the last record returned.
        let last = all.last().unwrap();
        let mut query = reader.query(&index, [last]);
        assert_eq!(query.next().unwrap().unwrap().read_id(), last);
        let mut record = somen_slow5::Record::default();
        assert_eq!(reader.read_record(&mut record).unwrap(), 0, "{name}");
    }
}

#[test]
fn query_works_over_an_in_memory_stream() {
    let bytes = std::fs::read(fixture("zstd-svb-zd.blow5")).unwrap();
    let mut reader = somen_slow5::Reader::new(Cursor::new(&bytes[..])).unwrap();
    let index = reader.build_index().unwrap();
    let id = index.entries()[3].read_id().to_owned();
    let got: Vec<_> = reader.query(&index, [&id]).map(Result::unwrap).collect();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].read_id(), id);
}

#[test]
fn index_from_another_file_is_an_error_not_wrong_records() {
    // Same reads, different offsets. The first record starts at the same
    // offset in both files, so it may still come back correctly.
    let index = index::fs::read(fixture("none-none.blow5.idx")).unwrap();
    let mut reader = Builder
        .build_from_path(fixture("zstd-svb-zd.blow5"))
        .unwrap();
    let ids: Vec<_> = index
        .entries()
        .iter()
        .map(|e| e.read_id().to_owned())
        .collect();
    let results: Vec<_> = reader.query(&index, &ids).collect();
    assert!(
        results.len() < ids.len(),
        "query stops after the first error"
    );
    assert!(results.last().unwrap().is_err());
    for record in results.iter().flatten() {
        assert_eq!(record.read_id(), ids[0]);
    }

    // A location that holds a different read.
    let mut honest = Builder.build_from_path(fixture("zlib-none.blow5")).unwrap();
    let real = honest.build_index().unwrap();
    let (a, b) = (&real.entries()[0], &real.entries()[1]);
    let mut swapped = Index::new();
    swapped
        .push(Entry::new(a.read_id(), b.offset(), b.size()))
        .unwrap();
    let mut reader = Builder.build_from_path(fixture("zlib-none.blow5")).unwrap();
    let err = reader
        .query(&swapped, [a.read_id()])
        .next()
        .unwrap()
        .unwrap_err();
    assert!(
        matches!(err, ReadError::Index(IndexError::Stale { .. })),
        "{err:?}"
    );
}

#[test]
fn corrupt_index_files_are_errors() {
    let bytes = std::fs::read(fixture("zlib-svb-zd.blow5.idx")).unwrap();
    for cut in 0..bytes.len() {
        assert!(Index::read(&bytes[..cut]).is_err(), "cut {cut}");
    }
    let mut dup = Vec::new();
    let mut index = Index::read(&bytes[..]).unwrap();
    let first = index.entries()[0].clone();
    assert!(matches!(
        index.push(first),
        Err(IndexError::DuplicateReadId(_))
    ));
    index.write(&mut dup).unwrap();
    assert_eq!(dup, bytes);
}
