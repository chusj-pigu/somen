//! Decodes every signal row of a POD5 file and reports throughput.
//!
//! ```text
//! cargo run --release -p somen-pod5 --example scan -- reads.pod5
//! ```

use std::time::Instant;

use somen_pod5::io::reader::Builder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: scan <file.pod5>")?;

    let start = Instant::now();
    let reader = Builder::default().build_from_path(&path)?;
    let (mut rows, mut samples, mut checksum) = (0u64, 0u64, 0i64);
    for row in reader.signal_rows() {
        let row = row?;
        let signal = row.signal()?;
        rows += 1;
        samples += signal.len() as u64;
        checksum += signal.iter().map(|&s| i64::from(s)).sum::<i64>();
    }
    let secs = start.elapsed().as_secs_f64();
    println!(
        "{rows} rows, {samples} samples, checksum {checksum}, {secs:.3} s, {:.1} Msamples/s",
        samples as f64 / secs / 1e6
    );
    Ok(())
}
