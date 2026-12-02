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

#[test]
fn header_holds_footer_metadata_and_owned_run_info() -> Result<(), Box<dyn std::error::Error>> {
    let reader = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let header: &pod5::Header = reader.header();
    assert_eq!(header.pod5_version(), "0.3.36");
    assert_eq!(header.file_identifier().len(), 36);

    let run_infos = header.run_infos();
    assert_eq!(run_infos.len(), 2);
    assert_eq!(run_infos[0].acquisition_id, "fixture-acquisition-0");
    assert_eq!(run_infos[0].sample_rate, 4000);
    assert_eq!(run_infos[1].sample_rate, 5000);

    // Every read resolves its run info through the header, like SAM read groups.
    for result in reader.reads() {
        let record = result?;
        let run_info = header
            .run_info(record.run_info()?)
            .expect("run info for read");
        assert!(run_info.acquisition_id.starts_with("fixture-acquisition-"));
    }

    // Owned records match the lazy ones field for field.
    for (lazy, owned) in reader.run_infos().zip(run_infos) {
        let lazy = lazy?;
        assert_eq!(&pod5::run_info::RecordBuf::try_from(&lazy)?, owned);
    }
    Ok(())
}

#[test]
fn query_returns_requested_reads_in_file_order_and_reports_missing()
-> Result<(), Box<dyn std::error::Error>> {
    use pod5::read::ReadId;

    let reader = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let index = reader.build_index()?;
    assert_eq!(index.len(), 7);

    let all: Vec<ReadId> = reader
        .reads()
        .map(|result| Ok(ReadId(*result?.read_id()?.as_bytes())))
        .collect::<Result<_, Box<dyn std::error::Error>>>()?;

    let absent: ReadId = "ffffffff-ffff-ffff-ffff-ffffffffffff".parse()?;
    // Reverse order, a duplicate, and one id that is not in the file.
    let wanted = [all[6], all[1], all[6], absent, all[3]];
    let query = reader.query(&index, wanted);
    assert_eq!(query.missing(), &[absent]);

    let found: Vec<ReadId> = query
        .map(|result| Ok(ReadId(*result?.read_id()?.as_bytes())))
        .collect::<Result<_, Box<dyn std::error::Error>>>()?;
    assert_eq!(found, vec![all[1], all[3], all[6]]);
    Ok(())
}

#[test]
fn read_ids_parse_and_display_round_trip() {
    use pod5::read::ReadId;

    let text = "00000000-0000-4000-8000-000000000001";
    let id: ReadId = text.parse().unwrap();
    assert_eq!(id.to_string(), text);
    assert_eq!(
        "00000000000040008000000000000001"
            .parse::<ReadId>()
            .unwrap(),
        id
    );
    for bad in [
        "",
        "xyz",
        "00000000-0000-4000-8000-00000000000g",
        "00000000+0000-4000-8000-000000000001",
    ] {
        assert!(bad.parse::<ReadId>().is_err(), "{bad}");
    }
}

#[test]
fn read_signal_joins_chunks_and_matches_uncompressed() -> Result<(), Box<dyn std::error::Error>> {
    fn signals(name: &str) -> Result<Vec<Vec<i16>>, Box<dyn std::error::Error>> {
        let reader = Builder::default().build_from_path(fixture(name))?;
        let mut buf = Vec::new();
        let mut out = Vec::new();
        for result in reader.reads() {
            let record = result?;
            let n = record.read_signal(&mut buf)?;
            assert_eq!(n as u64, record.num_samples()?);
            out.push(buf.clone());
        }
        Ok(out)
    }

    let compressed = signals("real-vbz.pod5")?;
    assert_eq!(compressed.len(), 7);
    assert_eq!(compressed, signals("real-uncompressed.pod5")?);

    // Joining every read's chunks gives the signal table in row order.
    let reader = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let mut table = Vec::new();
    for result in reader.signal_rows() {
        table.extend_from_slice(result?.signal()?);
    }
    assert_eq!(compressed.concat(), table);
    Ok(())
}

#[test]
fn read_signal_pa_applies_calibration() -> Result<(), Box<dyn std::error::Error>> {
    let reader = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let record = reader.reads().next().unwrap()?;
    let (mut raw, mut pa) = (Vec::new(), Vec::new());
    record.read_signal_pa(&mut raw, &mut pa)?;
    let (offset, scale) = (record.calibration_offset()?, record.calibration_scale()?);
    assert_eq!(raw.len(), pa.len());
    for (adc, value) in raw.iter().zip(&pa) {
        assert_eq!(*value, (f32::from(*adc) + offset) * scale);
    }
    Ok(())
}

#[test]
fn read_record_buf_copies_metadata_and_is_editable() -> Result<(), Box<dyn std::error::Error>> {
    let reader = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let mut header = reader.header().clone();
    for result in reader.reads() {
        let record = result?;
        let mut buf = pod5::read::RecordBuf::try_from(&record)?;
        assert_eq!(buf.read_id.to_string(), record.read_id()?.to_string());
        assert_eq!(buf.channel, record.channel()?);
        assert_eq!(buf.end_reason.as_deref(), record.end_reason()?);
        assert!(header.run_info(&buf.run_info).is_some());

        buf.end_reason = Some("signal_positive".to_owned());
        buf.channel += 1;
        assert_ne!(buf, pod5::read::RecordBuf::try_from(&record)?);
    }
    header.run_infos_mut()[0].sample_id = Some("renamed".to_owned());
    assert_ne!(&header, reader.header());
    Ok(())
}
