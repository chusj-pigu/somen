//! Reads every fixture written by slow5tools 1.5.0 and checks it against
//! the POD5 the fixtures were converted from (tests/fixtures/generate.sh).

use std::{collections::HashMap, path::PathBuf};

use serde_json::Value;
use somen_slow5::{RecordCompression, SignalCompression, io::reader::Builder};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn expected() -> HashMap<String, Value> {
    let text = std::fs::read_to_string(fixture("expected.json")).unwrap();
    let reads: Vec<Value> = serde_json::from_str(&text).unwrap();
    reads
        .into_iter()
        .map(|r| (r["read_id"].as_str().unwrap().to_owned(), r))
        .collect()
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

#[test]
fn every_compression_decodes_to_the_source_signal() {
    let expected = expected();
    for name in FILES {
        let mut reader = Builder.build_from_path(fixture(name)).unwrap();
        let header = reader.header().clone();
        assert_eq!(header.read_groups().len(), 2, "{name}");
        let mut seen = 0;
        for result in reader.records() {
            let record = result.unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let want = &expected[record.read_id()];
            let ctx = format!("{name} {}", record.read_id());
            let signal = record.signal().unwrap();
            assert_eq!(record.num_samples().unwrap(), signal.len(), "{ctx}");
            assert_eq!(
                signal.len() as u64,
                want["num_samples"].as_u64().unwrap(),
                "{ctx}"
            );
            let sum: i64 = signal.iter().map(|&s| i64::from(s)).sum();
            assert_eq!(sum, want["signal_sum"].as_i64().unwrap(), "{ctx}");
            let head: Vec<i64> = signal.iter().take(5).map(|&s| i64::from(s)).collect();
            let want_head: Vec<i64> = want["signal_head"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap())
                .collect();
            assert_eq!(head, want_head, "{ctx}");

            let group = &header.read_groups()[record.read_group() as usize];
            assert_eq!(group.run_id(), want["acquisition_id"].as_str(), "{ctx}");
            assert_eq!(
                record.sampling_rate(),
                want["sample_rate"].as_f64().unwrap()
            );
            assert_eq!(
                record.digitisation(),
                want["digitisation"].as_f64().unwrap()
            );
            assert_eq!(record.offset(), want["offset"].as_f64().unwrap(), "{ctx}");
            // POD5 stores scale as f32; SLOW5 range = scale * digitisation.
            let scale = want["scale"].as_f64().unwrap();
            assert!((record.calibration_scale() - scale).abs() < 1e-6, "{ctx}");
            assert_eq!(
                u64::from(record.channel().unwrap()),
                want["channel"].as_u64().unwrap()
            );
            assert_eq!(
                u64::from(record.well().unwrap()),
                want["well"].as_u64().unwrap()
            );
            assert_eq!(
                u64::from(record.read_number().unwrap()),
                want["read_number"].as_u64().unwrap()
            );
            assert_eq!(
                record.start_sample(),
                want["start_sample"].as_u64(),
                "{ctx}"
            );
            assert_eq!(
                record.median_before(),
                want["median_before"].as_f64(),
                "{ctx}"
            );
            assert_eq!(record.end_reason(), want["end_reason"].as_str(), "{ctx}");
            seen += 1;
        }
        assert_eq!(seen, expected.len(), "{name}");
    }
}

#[test]
fn header_reports_compression_and_version() {
    let reader = Builder
        .build_from_path(fixture("zstd-ex-zd.blow5"))
        .unwrap();
    let prefix = reader.header().prefix();
    assert!(prefix.binary);
    assert_eq!(prefix.version.to_string(), "0.2.0");
    assert_eq!(prefix.record_compression, RecordCompression::Zstd);
    assert_eq!(prefix.signal_compression, SignalCompression::ExZd);
    let group = &reader.header().read_groups()[1];
    assert_eq!(group.get("flow_cell_id"), Some("FIX001"));
    assert!(reader.header().aux_index("end_reason").is_some());
}

#[test]
fn truncated_blow5_is_an_error() {
    let bytes = std::fs::read(fixture("zlib-svb-zd.blow5")).unwrap();
    for cut in [bytes.len() - 5, bytes.len() - 200] {
        let mut reader = somen_slow5::Reader::new(&bytes[..cut]).unwrap();
        let errors: Vec<_> = reader.records().filter_map(Result::err).collect();
        assert!(
            matches!(errors.as_slice(), [somen_slow5::ReadError::MissingEof]),
            "cut {cut}: {errors:?}"
        );
    }
}

#[test]
fn read_record_reuses_one_record() {
    let mut reader = Builder
        .build_from_path(fixture("zstd-svb-zd.blow5"))
        .unwrap();
    let mut record = somen_slow5::Record::default();
    let mut positions = Vec::new();
    loop {
        let at = reader.position();
        if reader.read_record(&mut record).unwrap() == 0 {
            break;
        }
        positions.push((record.read_id().to_owned(), at));
    }
    assert_eq!(positions.len(), 10);
    assert!(positions.windows(2).all(|w| w[0].1 < w[1].1));
}

/// The format-independent trait gives the POD5 values the fixtures came from.
#[test]
fn core_record_trait_matches_source_pod5() {
    use somen_core::{EndReason, read::Record as CoreRecord};

    fn check(record: &dyn CoreRecord, want: &Value) {
        let id = record.read_id().unwrap().to_string();
        assert_eq!(id, want["read_id"].as_str().unwrap());
        assert_eq!(record.run_id().unwrap(), want["acquisition_id"].as_str());
        assert_eq!(
            record.num_samples().unwrap(),
            want["num_samples"].as_u64().unwrap()
        );
        assert_eq!(
            record.channel().unwrap().map(u64::from),
            want["channel"].as_u64()
        );
        assert_eq!(record.well().unwrap().map(u64::from), want["well"].as_u64());
        assert_eq!(
            record.start_sample().unwrap(),
            want["start_sample"].as_u64()
        );
        let label = record.end_reason().unwrap().unwrap();
        assert_eq!(
            EndReason::from_label(label).map(|r| r.as_str()),
            want["end_reason"].as_str()
        );
        let scale = f64::from(record.calibration_scale().unwrap());
        assert!((scale - want["scale"].as_f64().unwrap()).abs() < 1e-6);
        let mut signal = vec![1, 2, 3];
        record.read_signal(&mut signal).unwrap();
        assert_eq!(signal.len() as u64, want["num_samples"].as_u64().unwrap());
    }

    let expected = expected();
    for name in ["zstd-svb-zd.blow5", "reads.slow5"] {
        let mut reader = Builder.build_from_path(fixture(name)).unwrap();
        for result in reader.records() {
            let record = result.unwrap();
            check(&record, &expected[record.read_id()]);
        }
    }
}
