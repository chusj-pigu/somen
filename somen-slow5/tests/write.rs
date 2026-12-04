//! BLOW5 writer: round trips and byte comparison with slow5tools 1.5.0
//! output (tests/fixtures/generate.sh).

use std::path::PathBuf;

use somen_slow5::{
    AuxValue, Header, Reader, Record, RecordBuf, RecordCompression, SignalCompression, WriteError,
    io::{reader, writer},
};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

const RECORD: [RecordCompression; 3] = [
    RecordCompression::None,
    RecordCompression::Zlib,
    RecordCompression::Zstd,
];
const SIGNAL: [SignalCompression; 3] = [
    SignalCompression::None,
    SignalCompression::SvbZd,
    SignalCompression::ExZd,
];

fn fixture_name(rec: RecordCompression, sig: SignalCompression) -> String {
    format!("{}-{}.blow5", rec.name(), sig.name())
}

fn read_all(bytes: &[u8]) -> (Header, Vec<Record>) {
    let mut reader = Reader::new(bytes).unwrap();
    let header = reader.header().clone();
    let records = reader.records().map(Result::unwrap).collect();
    (header, records)
}

fn writer(rec: RecordCompression, sig: SignalCompression) -> writer::Writer<Vec<u8>> {
    writer::Builder::default()
        .set_record_compression(rec)
        .set_signal_compression(sig)
        .build_from_writer(Vec::new())
}

/// Records of the fixture with the given compression, as read.
fn source(rec: RecordCompression, sig: SignalCompression) -> (Header, Vec<Record>) {
    read_all(&std::fs::read(fixture(&fixture_name(rec, sig))).unwrap())
}

fn assert_same_reads(a: &[Record], b: &[Record], ctx: &str) {
    assert_eq!(a.len(), b.len(), "{ctx}");
    for (a, b) in a.iter().zip(b) {
        assert_eq!(RecordBuf::from(a), RecordBuf::from(b), "{ctx}");
        assert_eq!(a.signal().unwrap(), b.signal().unwrap(), "{ctx}");
    }
}

/// Uncompressed record bodies of a BLOW5 file, in order.
fn record_bodies(bytes: &[u8]) -> Vec<Vec<u8>> {
    let text_len = u32::from_le_bytes(bytes[64..68].try_into().unwrap()) as usize;
    let rec = bytes[9];
    let mut at = 68 + text_len;
    let mut out = Vec::new();
    while &bytes[at..at + 5] != b"5WOLB" {
        let len = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize;
        let stored = &bytes[at + 8..at + 8 + len];
        let mut body = Vec::new();
        let compression = match rec {
            0 => RecordCompression::None,
            1 => RecordCompression::Zlib,
            _ => RecordCompression::Zstd,
        };
        somen_slow5::codec::decompress_record(compression, stored, &mut body).unwrap();
        out.push(body);
        at += 8 + len;
    }
    assert_eq!(at + 5, bytes.len(), "nothing after the end marker");
    out
}

#[test]
fn every_compression_pair_round_trips_by_copy_and_by_samples() {
    let (header, original) = source(RecordCompression::Zlib, SignalCompression::SvbZd);
    for rec in RECORD {
        for sig in SIGNAL {
            let ctx = format!("{} {}", rec.name(), sig.name());
            // Sources in every signal compression exercise both the copy
            // fast path and decode-and-re-encode.
            for src_sig in SIGNAL {
                let (_, src) = source(RecordCompression::None, src_sig);
                let mut w = writer(rec, sig);
                w.write_header(&header).unwrap();
                for record in &src {
                    w.copy_record(&RecordBuf::from(record), record).unwrap();
                }
                let bytes = w.finish().unwrap();
                let (read_header, back) = read_all(&bytes);
                assert_eq!(read_header.read_groups(), header.read_groups(), "{ctx}");
                assert_eq!(read_header.aux_fields(), header.aux_fields(), "{ctx}");
                assert_eq!(read_header.prefix().record_compression, rec, "{ctx}");
                assert_eq!(read_header.prefix().signal_compression, sig, "{ctx}");
                assert_same_reads(
                    &back,
                    &original,
                    &format!("{ctx} copy from {}", src_sig.name()),
                );
            }

            let mut w = writer(rec, sig);
            w.write_header(&header).unwrap();
            for record in &original {
                w.write_record(&RecordBuf::from(record), &record.signal().unwrap())
                    .unwrap();
            }
            let bytes = w.finish().unwrap();
            assert_same_reads(&read_all(&bytes).1, &original, &format!("{ctx} samples"));
        }
    }
}

#[test]
fn output_matches_slow5tools_bytes() {
    for rec in RECORD {
        for sig in SIGNAL {
            let name = fixture_name(rec, sig);
            let reference = std::fs::read(fixture(&name)).unwrap();
            let (header, records) = read_all(&reference);
            let mut w = writer(rec, sig);
            w.write_header(&header).unwrap();
            for record in &records {
                w.write_record(&RecordBuf::from(record), &record.signal().unwrap())
                    .unwrap();
            }
            let index = w.index().clone();
            let ours = w.finish().unwrap();

            // Prefix and header text are identical.
            let text_len = u32::from_le_bytes(reference[64..68].try_into().unwrap()) as usize;
            assert_eq!(
                ours[..68 + text_len],
                reference[..68 + text_len],
                "{name} header"
            );
            // So are the uncompressed records: field encoding, aux
            // sentinels and signal coding all match slow5lib.
            assert_eq!(
                record_bodies(&ours),
                record_bodies(&reference),
                "{name} records"
            );
            // Without record compression that makes the whole file, and the
            // writer's index, equal to slow5tools'. Compressed records are
            // valid zlib and zstd but differ in bytes: slow5tools uses C
            // zlib and an older libzstd, somen miniz_oxide and libzstd 1.6.
            let built = Reader::new(&ours[..]).unwrap().build_index().unwrap();
            assert_eq!(index, built, "{name}");
            if rec == RecordCompression::None {
                assert_eq!(ours, reference, "{name}");
                let mut idx = Vec::new();
                index.write(&mut idx).unwrap();
                let slow5tools_idx = std::fs::read(fixture(&format!("{name}.idx"))).unwrap();
                assert_eq!(idx, slow5tools_idx, "{name} index");
            }
        }
    }
}

#[test]
fn metadata_edits_round_trip() {
    let (mut header, records) = source(RecordCompression::Zstd, SignalCompression::SvbZd);
    header.read_groups_mut()[1].insert("sample_id", "edited-sample");
    header.read_groups_mut()[0].remove("software");
    let mut extra = somen_slow5::ReadGroup::from_attributes([("run_id", "new-run")]);
    extra.insert("sample_id", "third");
    let group = header.push_read_group(extra);
    assert_eq!(group, 2);

    let mut w = writer(RecordCompression::Zstd, SignalCompression::SvbZd);
    w.write_header(&header).unwrap();
    for (i, record) in records.iter().enumerate() {
        let mut buf = RecordBuf::from(record);
        if i == 0 {
            buf.read_group = 2;
            buf.range = 1234.5;
            assert!(buf.set_aux(&header, "channel_number", AuxValue::String("42".into())));
            assert!(buf.set_aux(&header, "median_before", AuxValue::Missing));
            assert!(!buf.set_aux(&header, "no_such_field", AuxValue::Missing));
        }
        w.copy_record(&buf, record).unwrap();
    }
    let bytes = w.finish().unwrap();
    let (back_header, back) = read_all(&bytes);
    assert_eq!(back_header.read_groups().len(), 3);
    assert_eq!(
        back_header.read_groups()[1].get("sample_id"),
        Some("edited-sample")
    );
    assert_eq!(back_header.read_groups()[0].get("software"), None);
    assert!(back_header.read_groups()[1].get("software").is_some());
    assert_eq!(back_header.read_groups()[2].run_id(), Some("new-run"));
    let first = &back[0];
    assert_eq!(first.read_group(), 2);
    assert_eq!(first.range(), 1234.5);
    assert_eq!(first.group().unwrap().get("sample_id"), Some("third"));
    assert_eq!(
        first.aux("channel_number"),
        Some(&AuxValue::String("42".into()))
    );
    assert_eq!(first.aux("median_before"), None);
    assert_eq!(first.signal().unwrap(), records[0].signal().unwrap());
    assert_same_reads(&back[1..], &records[1..], "untouched reads");
}

#[test]
fn invalid_writes_are_typed_errors() {
    let (header, records) = source(RecordCompression::None, SignalCompression::None);
    let record = &records[0];
    let buf = RecordBuf::from(record);
    let samples = record.signal().unwrap();

    let mut w = writer(RecordCompression::None, SignalCompression::None);
    assert!(matches!(
        w.write_record(&buf, &samples),
        Err(WriteError::NoHeader)
    ));
    w.write_header(&header).unwrap();
    assert!(matches!(
        w.write_header(&header),
        Err(WriteError::HeaderWritten)
    ));

    let mut bad = buf.clone();
    bad.aux.pop();
    assert!(matches!(
        w.write_record(&bad, &samples),
        Err(WriteError::AuxCount { .. })
    ));
    let mut bad = buf.clone();
    bad.read_group = 9;
    assert!(matches!(
        w.write_record(&bad, &samples),
        Err(WriteError::ReadGroup { read_group: 9, .. })
    ));
    let mut bad = buf.clone();
    bad.read_id = "a\tb".into();
    assert!(matches!(
        w.write_record(&bad, &samples),
        Err(WriteError::BadReadId(_))
    ));
    let mut bad = buf.clone();
    bad.set_aux(&header, "end_reason", AuxValue::Enum(200));
    assert!(matches!(
        w.write_record(&bad, &samples),
        Err(WriteError::Aux { .. })
    ));
    let mut bad = buf.clone();
    bad.set_aux(&header, "read_number", AuxValue::UInt(u64::MAX));
    assert!(matches!(
        w.write_record(&bad, &samples),
        Err(WriteError::Aux { .. })
    ));

    w.write_record(&buf, &samples).unwrap();
    assert!(matches!(
        w.write_record(&buf, &samples),
        Err(WriteError::Index(somen_slow5::IndexError::DuplicateReadId(
            _
        )))
    ));

    let mut edited = header.clone();
    edited.read_groups_mut()[0].insert("note", "two\tcolumns");
    let mut w = writer(RecordCompression::None, SignalCompression::None);
    assert!(matches!(
        w.write_header(&edited),
        Err(WriteError::BadAttribute(_))
    ));
}

#[test]
fn unfinished_output_reads_as_truncated() {
    let (header, records) = source(RecordCompression::Zstd, SignalCompression::SvbZd);
    let mut w = writer(RecordCompression::Zstd, SignalCompression::SvbZd);
    w.write_header(&header).unwrap();
    for record in &records {
        w.copy_record(&RecordBuf::from(record), record).unwrap();
    }
    let complete = w.finish().unwrap();
    let unfinished = &complete[..complete.len() - 5];
    let mut reader = Reader::new(unfinished).unwrap();
    let results: Vec<_> = reader.records().collect();
    assert!(matches!(
        results.last(),
        Some(Err(somen_slow5::ReadError::MissingEof))
    ));
}

#[test]
fn writes_to_a_path() {
    let (header, records) = source(RecordCompression::Zlib, SignalCompression::SvbZd);
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("writer-path.blow5");
    let mut w = writer::Builder::default().build_from_path(&path).unwrap();
    w.write_header(&header).unwrap();
    for record in &records {
        w.copy_record(&RecordBuf::from(record), record).unwrap();
    }
    w.finish().unwrap();
    let mut reader = reader::Builder.build_from_path(&path).unwrap();
    let back: Vec<_> = reader.records().map(Result::unwrap).collect();
    assert_same_reads(&back, &records, "path");
}
