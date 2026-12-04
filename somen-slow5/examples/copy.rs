//! Rewrites a SLOW5/BLOW5 file as BLOW5 with the chosen compression, and
//! reports throughput.
//!
//! ```text
//! cargo run --release -p somen-slow5 --example copy -- in.blow5 out.blow5 zstd svb-zd
//! cargo run --release -p somen-slow5 --example copy -- in.blow5 out.blow5 zlib ex-zd --reencode
//! ```
//!
//! By default signal is copied without decoding when the input already uses
//! the output signal compression. `--reencode` decodes and re-encodes every
//! record, which measures the full write path.

use std::time::Instant;

use somen_slow5::{
    Record, RecordBuf, RecordCompression, SignalCompression,
    io::{reader, writer},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: copy <in> <out> <none|zlib|zstd> <none|svb-zd|ex-zd> [--reencode]";
    let [input, output, rec, sig, rest @ ..] = args.as_slice() else {
        return Err(usage.into());
    };
    let reencode = rest.iter().any(|a| a == "--reencode");
    let rec = match rec.as_str() {
        "none" => RecordCompression::None,
        "zlib" => RecordCompression::Zlib,
        "zstd" => RecordCompression::Zstd,
        _ => return Err(usage.into()),
    };
    let sig = match sig.as_str() {
        "none" => SignalCompression::None,
        "svb-zd" => SignalCompression::SvbZd,
        "ex-zd" => SignalCompression::ExZd,
        _ => return Err(usage.into()),
    };

    let start = Instant::now();
    let mut reader = reader::Builder.build_from_path(input)?;
    let mut writer = writer::Builder::default()
        .set_record_compression(rec)
        .set_signal_compression(sig)
        .build_from_path(output)?;
    writer.write_header(reader.header())?;
    let mut record = Record::default();
    let mut samples = Vec::new();
    let mut n = 0u64;
    while reader.read_record(&mut record)? != 0 {
        let buf = RecordBuf::from(&record);
        if reencode {
            samples.clear();
            record.read_signal(&mut samples)?;
            writer.write_record(&buf, &samples)?;
        } else {
            writer.copy_record(&buf, &record)?;
        }
        n += 1;
    }
    writer.finish()?;
    println!(
        "{n} reads, {} {}, {:.3} s",
        rec.name(),
        sig.name(),
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
