//! Writer round trips (somen-j6i.6) and metadata edits (ADR 0001 s8a).

use std::path::{Path, PathBuf};

use somen_pod5::{
    self as pod5,
    io::{Writer, reader::Builder, writer::WriteError},
    read::{ReadId, RecordBuf},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("somen-writer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// (metadata, signal) for every read, in file order, as Debug text so NaN
/// fields (common in real files) compare equal.
fn contents(path: &Path) -> Result<Vec<String>> {
    Ok(records(path)?.iter().map(|r| format!("{r:?}")).collect())
}

fn records(path: &Path) -> Result<Vec<(RecordBuf, Vec<i16>)>> {
    let reader = Builder::default().build_from_path(path)?;
    let mut out = Vec::new();
    for result in reader.reads() {
        let record = result?;
        out.push((RecordBuf::try_from(&record)?, record.signal()?));
    }
    Ok(out)
}

fn copy_with(
    input: &Path,
    output: &Path,
    edit_header: impl FnOnce(&mut pod5::Header),
    mut edit: impl FnMut(&mut RecordBuf),
) -> Result<String> {
    let reader = Builder::default().build_from_path(input)?;
    let mut header = reader.header().clone();
    edit_header(&mut header);
    let mut writer = Writer::new(std::fs::File::create(output)?);
    writer.write_header(&header)?;
    for result in reader.reads() {
        let record = result?;
        let mut buf = RecordBuf::try_from(&record)?;
        edit(&mut buf);
        writer.copy_record(&buf, &record)?;
    }
    let id = writer.file_identifier().to_owned();
    writer.finish()?;
    Ok(id)
}

#[test]
fn copy_round_trips_every_field_and_sample() -> Result {
    for name in ["real-vbz.pod5", "real-uncompressed.pod5", "split-1.pod5"] {
        let output = scratch(&format!("copy-{name}"));
        let id = copy_with(&fixture(name), &output, |_| {}, |_| {})?;

        let before = Builder::default().build_from_path(fixture(name))?;
        let after = Builder::default().build_from_path(&output)?;
        assert_eq!(after.header().file_identifier(), id);
        assert_ne!(
            after.header().file_identifier(),
            before.header().file_identifier()
        );
        assert_eq!(
            after.header().run_infos(),
            before.header().run_infos(),
            "{name}"
        );
        assert_eq!(contents(&output)?, contents(&fixture(name))?, "{name}");
    }
    Ok(())
}

#[test]
fn metadata_edits_are_written_and_signal_is_unchanged() -> Result {
    let output = scratch("edited.pod5");
    copy_with(
        &fixture("real-vbz.pod5"),
        &output,
        |header| header.run_infos_mut()[0].sample_id = Some("renamed".to_owned()),
        |buf| {
            buf.end_reason = Some("api_request".to_owned());
            buf.pore_type = Some("edited_pore".to_owned());
        },
    )?;

    let reader = Builder::default().build_from_path(&output)?;
    assert_eq!(
        reader.header().run_infos()[0].sample_id.as_deref(),
        Some("renamed")
    );
    let original = records(&fixture("real-vbz.pod5"))?;
    let edited = records(&output)?;
    for ((before, before_signal), (after, after_signal)) in original.iter().zip(&edited) {
        assert_eq!(after.end_reason.as_deref(), Some("api_request"));
        assert_eq!(after.pore_type.as_deref(), Some("edited_pore"));
        assert_eq!(after.read_id, before.read_id);
        assert_eq!(after_signal, before_signal);
    }
    Ok(())
}

#[test]
fn new_signal_is_chunked_and_round_trips() -> Result {
    let source = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let header = source.header().clone();
    let template = RecordBuf::try_from(&source.reads().next().unwrap()?)?;

    let output = scratch("new-signal.pod5");
    let mut writer = Writer::new(std::fs::File::create(&output)?);
    writer.write_header(&header)?;
    let mut expected = Vec::new();
    for (i, len) in [0usize, 1, 102_400, 250_000].into_iter().enumerate() {
        let mut buf = template.clone();
        buf.read_id = ReadId([i as u8 + 1; 16]);
        let samples: Vec<i16> = (0..len)
            .map(|x| ((x * 7919) % 2000) as i16 - 1000)
            .collect();
        writer.write_record(&buf, &samples)?;
        expected.push((buf, samples));
    }
    writer.finish()?;

    let reader = Builder::default().build_from_path(&output)?;
    let chunks: Vec<usize> = reader
        .reads()
        .map(|r| r.unwrap().signal_row_indexes().unwrap().len())
        .collect();
    assert_eq!(chunks, [0, 1, 1, 3]);
    let expected: Vec<String> = expected.iter().map(|r| format!("{r:?}")).collect();
    assert_eq!(contents(&output)?, expected);
    Ok(())
}

#[test]
fn invalid_writes_are_rejected() -> Result {
    let source = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let record = source.reads().next().unwrap()?;
    let buf = RecordBuf::try_from(&record)?;

    let mut writer = Writer::new(Vec::new());
    assert!(matches!(
        writer.write_record(&buf, &[]),
        Err(WriteError::MissingHeader)
    ));

    writer.write_header(source.header())?;
    assert!(matches!(
        writer.write_header(source.header()),
        Err(WriteError::HeaderAlreadyWritten)
    ));

    let mut unknown = buf.clone();
    unknown.run_info = "not-in-header".to_owned();
    assert!(matches!(
        writer.write_record(&unknown, &[]),
        Err(WriteError::UnknownRunInfo { .. })
    ));

    let mut bad_end = buf.clone();
    bad_end.end_reason = Some("finished".to_owned());
    assert!(matches!(
        writer.write_record(&bad_end, &[]),
        Err(WriteError::InvalidEndReason { .. })
    ));

    writer.copy_record(&buf, &record)?;
    assert!(matches!(
        writer.copy_record(&buf, &record),
        Err(WriteError::DuplicateReadId(_))
    ));
    Ok(())
}

#[test]
fn writes_to_a_non_seekable_sink() -> Result {
    let source = Builder::default().build_from_path(fixture("real-vbz.pod5"))?;
    let mut writer = Writer::new(Vec::new());
    writer.write_header(source.header())?;
    for result in source.reads() {
        let record = result?;
        writer.copy_record(&RecordBuf::try_from(&record)?, &record)?;
    }
    let bytes = writer.finish()?;
    let path = scratch("from-vec.pod5");
    std::fs::write(&path, bytes)?;
    assert_eq!(contents(&path)?, contents(&fixture("real-vbz.pod5"))?);
    Ok(())
}
