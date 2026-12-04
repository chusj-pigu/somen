//! Builds a read-id index for a SLOW5/BLOW5 file and times queries.
//!
//! ```text
//! cargo run --release -p somen-slow5 --example query -- reads.blow5
//! cargo run --release -p somen-slow5 --example query -- reads.blow5 --write-index out.idx
//! cargo run --release -p somen-slow5 --example query -- reads.blow5 --metadata-only
//! ```
//!
//! Loads `<file>.idx` when it exists, otherwise builds the index by scanning.
//! Then fetches every 7th read (requested in reverse order) through the
//! index and, for comparison, by scanning the whole file.

use std::{collections::HashSet, time::Instant};

use somen_slow5::{index, io::reader::Builder};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("usage: query <file> [--write-index <out.idx>]")?;
    let (mut write_to, mut metadata_only) = (None, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write-index" => write_to = Some(args.next().ok_or("--write-index needs a path")?),
            "--metadata-only" => metadata_only = true,
            other => return Err(format!("unknown argument {other}").into()),
        }
    }

    let start = Instant::now();
    let idx_path = index::path_for(&path);
    let (index, source) = if write_to.is_none() && idx_path.exists() {
        (index::fs::read(&idx_path)?, "loaded")
    } else {
        (Builder.build_from_path(&path)?.build_index()?, "built")
    };
    println!(
        "index {source}: {} reads, {:.3} s",
        index.len(),
        start.elapsed().as_secs_f64()
    );
    if let Some(out) = write_to {
        index::fs::write(&out, &index)?;
        println!("wrote {out}");
    }

    let mut ids: Vec<&str> = index
        .entries()
        .iter()
        .step_by(7)
        .map(|e| e.read_id())
        .collect();
    ids.reverse();

    let start = Instant::now();
    let mut reader = Builder.build_from_path(&path)?;
    let (mut n, mut samples) = (0usize, 0usize);
    let mut signal = Vec::new();
    for record in reader.query(&index, &ids) {
        let record = record?;
        n += 1;
        if metadata_only {
            samples += record.num_samples()?;
        } else {
            signal.clear();
            record.read_signal(&mut signal)?;
            samples += signal.len();
        }
    }
    println!(
        "query {n} reads ({samples} samples): {:.3} s",
        start.elapsed().as_secs_f64()
    );

    let start = Instant::now();
    let wanted: HashSet<&str> = ids.iter().copied().collect();
    let mut reader = Builder.build_from_path(&path)?;
    let (mut n, mut samples) = (0usize, 0usize);
    for record in reader.records() {
        let record = record?;
        if wanted.contains(record.read_id()) {
            n += 1;
            if metadata_only {
                samples += record.num_samples()?;
            } else {
                signal.clear();
                record.read_signal(&mut signal)?;
                samples += signal.len();
            }
        }
    }
    println!(
        "scan  {n} reads ({samples} samples): {:.3} s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
