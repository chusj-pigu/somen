//! Copies a POD5 file, optionally setting every read's end reason.
//!
//! The usage is `cargo run --release --example pod5_copy <src> <dst> [end_reason]`.
//! Signal is copied without re-encoding; only metadata changes.

use std::{env, fs::File, io::BufWriter};

use somen_pod5::{
    io::{Writer, reader::Builder},
    read::RecordBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let src = args.next().ok_or("missing source")?;
    let dst = args.next().ok_or("missing destination")?;
    let end_reason = args.next();

    let reader = Builder::default().build_from_path(src)?;
    let mut writer = Writer::new(BufWriter::new(File::create(dst)?));
    writer.write_header(reader.header())?;
    for result in reader.reads() {
        let record = result?;
        let mut buf = RecordBuf::try_from(&record)?;
        if let Some(end_reason) = &end_reason {
            buf.end_reason = Some(end_reason.clone());
        }
        writer.copy_record(&buf, &record)?;
    }
    writer.finish()?;
    Ok(())
}
