//! Reads every record of a SLOW5/BLOW5 file and reports throughput.
//!
//! ```text
//! cargo run --release -p somen-slow5 --example scan -- reads.blow5
//! cargo run --release -p somen-slow5 --example scan -- reads.blow5 --metadata-only
//! ```

use std::time::Instant;

use somen_slow5::{Record, io::reader::Builder};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: scan <file> [--metadata-only]")?;
    let metadata_only = args.next().as_deref() == Some("--metadata-only");

    let start = Instant::now();
    let mut reader = Builder.build_from_path(&path)?;
    let mut record = Record::default();
    let mut signal = Vec::new();
    let (mut reads, mut samples, mut checksum) = (0u64, 0u64, 0i64);
    while reader.read_record(&mut record)? != 0 {
        reads += 1;
        if metadata_only {
            samples += record.num_samples()? as u64;
        } else {
            signal.clear();
            record.read_signal(&mut signal)?;
            samples += signal.len() as u64;
            checksum += signal.iter().map(|&s| i64::from(s)).sum::<i64>();
        }
    }
    let secs = start.elapsed().as_secs_f64();
    println!(
        "{reads} reads, {samples} samples, checksum {checksum}, {secs:.3} s, {:.1} Msamples/s",
        samples as f64 / secs / 1e6
    );
    Ok(())
}
