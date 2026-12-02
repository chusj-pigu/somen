//! The default (non-`backend`) API follows noodles conventions (ADR 0001).

use std::path::{Path, PathBuf};

use somen_pod5::{self as pod5, io::reader::Builder};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn reads_iterate_with_inherent_accessors() -> Result<(), Box<dyn std::error::Error>> {
    let reader: pod5::Reader = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;

    let mut read_numbers = Vec::new();
    for result in reader.reads() {
        let record: pod5::read::Record = result?;
        read_numbers.push(record.read_number()?);
        assert_eq!(record.read_id()?.as_bytes().len(), 16);
    }
    assert_eq!(read_numbers.len(), 7);
    assert_eq!(read_numbers[0], 100);

    let acquisitions: Vec<String> = reader
        .run_infos()
        .map(|result| Ok(result?.acquisition_id()?.to_owned()))
        .collect::<Result<_, Box<dyn std::error::Error>>>()?;
    assert_eq!(acquisitions.len(), 2);

    let mut samples = 0usize;
    for result in reader.signal_rows() {
        let row: pod5::signal::Record = result?;
        samples += row.signal()?.len();
    }
    assert!(samples > 0);
    Ok(())
}

#[test]
fn concurrent_reader_is_opt_in() -> Result<(), Box<dyn std::error::Error>> {
    let reader: pod5::Reader<pod5::io::reader::Atomic> = Builder::default()
        .concurrent()
        .build_from_path(fixture("real-vbz.pod5"))?;
    assert_eq!(reader.reads().count(), 7);
    Ok(())
}

#[test]
fn public_errors_are_thread_safe_and_convert_to_io() {
    fn check<E: std::error::Error + Send + Sync + 'static>()
    where
        std::io::Error: From<E>,
    {
    }
    check::<pod5::io::reader::OpenError>();
    check::<pod5::read::Error>();
    check::<pod5::run_info::Error>();
    check::<pod5::signal::Error>();
    check::<pod5::file::table::TableAccessError>();
}

#[test]
fn open_error_does_not_repeat_its_cause() {
    let error = Builder::default()
        .build_from_path(fixture("does-not-exist.pod5"))
        .err()
        .unwrap();
    let top = error.to_string();
    let cause = std::error::Error::source(&error).unwrap().to_string();
    assert!(!top.contains(&cause), "{top:?} repeats {cause:?}");
    assert_eq!(
        std::io::Error::from(error).kind(),
        std::io::ErrorKind::NotFound
    );
}

#[test]
fn io_result_functions_can_use_question_mark() -> std::io::Result<()> {
    let reader = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    for result in reader.reads() {
        let record = result?;
        let _ = record.channel()?;
    }
    Ok(())
}
