//! Record and signal decompression.
//!
//! BLOW5 compresses in two layers: the signal field first (none, svb-zd or
//! ex-zd), then the whole record (none, zlib or zstd). See slow5lib
//! `slow5_press.c` for the reference.

use std::{error, fmt, io::Read};

use crate::header::{RecordCompression, SignalCompression};

thread_local! {
    /// One zstd decompression context per thread. Creating a context per
    /// record costs about a third of the time for a 4000-sample record
    /// (somen-ikx.4 spike).
    static ZSTD: std::cell::RefCell<Option<zstd::bulk::Decompressor<'static>>> =
        const { std::cell::RefCell::new(None) };
    /// Inflate state for [`decompress_record_prefix`], reused per thread.
    static INFLATE: std::cell::RefCell<Option<Box<miniz_oxide::inflate::core::DecompressorOxide>>> =
        const { std::cell::RefCell::new(None) };
}

/// Error decompressing a record or decoding its signal.
#[derive(Debug)]
#[non_exhaustive]
pub enum CodecError {
    /// zlib or zstd failed.
    Record(std::io::Error),
    /// A zstd frame does not record its decompressed size.
    UnknownZstdSize,
    /// The signal payload is shorter than its header says.
    TruncatedSignal,
    /// An ex-zd payload uses a version this crate does not know.
    UnsupportedExZdVersion(u8),
    /// The signal decoder rejected the payload.
    Signal(String),
    /// A decoded signal has a different length than its header says.
    LengthMismatch {
        /// Length from the payload header.
        expected: usize,
        /// Length actually decoded.
        actual: usize,
    },
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record(_) => f.write_str("cannot decompress record"),
            Self::UnknownZstdSize => f.write_str("zstd frame has no content size"),
            Self::TruncatedSignal => f.write_str("signal payload is truncated"),
            Self::UnsupportedExZdVersion(v) => write!(f, "unsupported ex-zd version {v}"),
            Self::Signal(msg) => write!(f, "cannot decode signal: {msg}"),
            Self::LengthMismatch { expected, actual } => {
                write!(f, "signal has {actual} samples, expected {expected}")
            }
        }
    }
}

impl error::Error for CodecError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Record(e) => Some(e),
            _ => None,
        }
    }
}

/// Decompresses one stored record into `out` (cleared first).
///
/// zlib records are zlib-wrapped DEFLATE streams; zstd records are single
/// frames that record their content size.
pub fn decompress_record(
    compression: RecordCompression,
    stored: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), CodecError> {
    out.clear();
    match compression {
        RecordCompression::None => out.extend_from_slice(stored),
        RecordCompression::Zlib => {
            flate2::bufread::ZlibDecoder::new(stored)
                .read_to_end(out)
                .map_err(CodecError::Record)?;
        }
        RecordCompression::Zstd => {
            let size = zstd::zstd_safe::get_frame_content_size(stored)
                .ok()
                .flatten()
                .ok_or(CodecError::UnknownZstdSize)?;
            let size = usize::try_from(size).map_err(|_| CodecError::UnknownZstdSize)?;
            out.try_reserve_exact(size).map_err(|e| {
                CodecError::Record(std::io::Error::new(std::io::ErrorKind::OutOfMemory, e))
            })?;
            ZSTD.with_borrow_mut(|dctx| {
                let dctx = match dctx {
                    Some(dctx) => dctx,
                    None => {
                        dctx.insert(zstd::bulk::Decompressor::new().map_err(CodecError::Record)?)
                    }
                };
                dctx.decompress_to_buffer(stored, out)
                    .map_err(CodecError::Record)
            })?;
        }
    }
    Ok(())
}

/// Encodes `samples` with `compression`, appending the payload to `out`.
/// Returns the record's `len_raw_signal`: the sample count without signal
/// compression, the payload length in bytes with it (slow5lib).
pub fn encode_signal(compression: SignalCompression, samples: &[i16], out: &mut Vec<u8>) -> u64 {
    let start = out.len();
    match compression {
        SignalCompression::None => {
            out.reserve(samples.len() * 2);
            for s in samples {
                out.extend_from_slice(&s.to_le_bytes());
            }
            return samples.len() as u64;
        }
        SignalCompression::SvbZd => {
            out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
            out.extend_from_slice(&svb::encode_svbzd(samples));
        }
        SignalCompression::ExZd => out.extend_from_slice(&svb::encode_exzd(samples)),
    }
    (out.len() - start) as u64
}

/// Decompresses at least the first `want` bytes of a stored record into
/// `out` (cleared first), or the whole record if it is shorter.
///
/// zlib streams are inflated only as far as needed, as slow5lib does when
/// indexing: a read id sits in the first bytes. (flate2's streaming API
/// inflates into a 32 KiB window first, which for typical records is most
/// of the record.) zstd decodes whole blocks, so it falls back to
/// [`decompress_record`].
pub fn decompress_record_prefix(
    compression: RecordCompression,
    stored: &[u8],
    want: usize,
    out: &mut Vec<u8>,
) -> Result<(), CodecError> {
    match compression {
        RecordCompression::None => {
            out.clear();
            out.extend_from_slice(&stored[..want.min(stored.len())]);
            Ok(())
        }
        RecordCompression::Zlib => inflate_prefix(stored, want, out),
        RecordCompression::Zstd => decompress_record(compression, stored, out),
    }
}

/// Inflates the first `want` bytes of a zlib stream into `out`.
///
/// The output buffer is non-wrapping and exactly `want` bytes, so
/// miniz_oxide stops as soon as it is full. Back-references in that prefix
/// can only point inside it, so no window is needed.
fn inflate_prefix(stored: &[u8], want: usize, out: &mut Vec<u8>) -> Result<(), CodecError> {
    use miniz_oxide::inflate::{
        TINFLStatus,
        core::{decompress, inflate_flags},
    };

    out.resize(want, 0);
    let flags = inflate_flags::TINFL_FLAG_PARSE_ZLIB_HEADER
        | inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF
        | inflate_flags::TINFL_FLAG_IGNORE_ADLER32;
    let (status, written) = INFLATE.with_borrow_mut(|state| {
        let state = state.get_or_insert_with(Box::default);
        state.init();
        let (status, _, written) = decompress(state, stored, out, 0, flags);
        (status, written)
    });
    out.truncate(written);
    match status {
        TINFLStatus::Done | TINFLStatus::HasMoreOutput => Ok(()),
        other => Err(CodecError::Record(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("zlib: {other:?}"),
        ))),
    }
}

/// Number of samples in a signal payload, read from its header without
/// decoding it.
pub fn signal_len(compression: SignalCompression, payload: &[u8]) -> Result<usize, CodecError> {
    match compression {
        SignalCompression::None => Ok(payload.len() / 2),
        SignalCompression::SvbZd => Ok(read_u32(payload, 0)? as usize),
        SignalCompression::ExZd => {
            let version = *payload.first().ok_or(CodecError::TruncatedSignal)?;
            if version != 0 {
                return Err(CodecError::UnsupportedExZdVersion(version));
            }
            Ok(read_u64(payload, 1)? as usize)
        }
    }
}

/// Decodes a signal payload, appending the samples to `out`.
pub fn decode_signal(
    compression: SignalCompression,
    payload: &[u8],
    out: &mut Vec<i16>,
) -> Result<(), CodecError> {
    let expected = signal_len(compression, payload)?;
    let start = out.len();
    match compression {
        SignalCompression::None => out.extend(
            payload
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| i16::from_le_bytes(b)),
        ),
        // svb's fused decoders with runtime SIMD dispatch (`simd-auto`):
        // about 14x a scalar loop for svb-zd, and the fused ex-zd decoder
        // beats the 3-pass one at every record size (somen-8qt).
        SignalCompression::SvbZd => svb::decode_svbzd_fused_into(&payload[4..], expected, out)
            .map_err(|e| CodecError::Signal(e.to_string()))?,
        SignalCompression::ExZd => svb::decode_exzd_fused_into(payload, out)
            .map_err(|e| CodecError::Signal(e.to_string()))?,
    }
    let actual = out.len() - start;
    if actual != expected {
        return Err(CodecError::LengthMismatch { expected, actual });
    }
    Ok(())
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, CodecError> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .ok_or(CodecError::TruncatedSignal)
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64, CodecError> {
    bytes
        .get(at..at + 8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .ok_or(CodecError::TruncatedSignal)
}

/// svb-zd: 32-bit classic StreamVByte over zig-zag deltas of samples widened
/// to i32 (slow5lib `ptr_depress_svb_zd`).
///
/// A straightforward scalar decoder written from the slow5lib source. The
/// reader uses the `svb` crate's SIMD decoder; this one is an independent
/// oracle for tests.
#[cfg(test)]
mod svb_zd {
    use super::CodecError;

    /// Decodes `n` samples from StreamVByte bytes (without the u32 count
    /// prefix), appending to `out`.
    ///
    /// Layout: `ceil(n / 4)` control bytes, two bits per value giving its
    /// byte length minus one, then the little-endian value bytes.
    pub fn decode(data: &[u8], n: usize, out: &mut Vec<i16>) -> Result<(), CodecError> {
        let control_len = n.div_ceil(4);
        let (control, mut values) = data
            .split_at_checked(control_len)
            .ok_or(CodecError::TruncatedSignal)?;
        out.reserve(n);
        let mut prev: i32 = 0;
        for i in 0..n {
            let len = usize::from((control[i / 4] >> ((i % 4) * 2)) & 3) + 1;
            let (bytes, rest) = values
                .split_at_checked(len)
                .ok_or(CodecError::TruncatedSignal)?;
            values = rest;
            let mut word = [0u8; 4];
            word[..len].copy_from_slice(bytes);
            let zz = u32::from_le_bytes(word);
            let delta = ((zz >> 1) as i32) ^ -((zz & 1) as i32);
            prev = prev.wrapping_add(delta);
            out.push(prev as i16);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_prefix_matches_full_decompression() {
        use std::io::Write;

        // Repetitive enough for long back-references, plus a non-repeating
        // tail.
        let mut data: Vec<u8> = b"0123456789abcdef".repeat(5000);
        data.extend((0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&data).unwrap();
        let zlib = z.finish().unwrap();
        let zstd = zstd::bulk::compress(&data, 3).unwrap();

        let mut out = Vec::new();
        for (compression, stored) in [
            (RecordCompression::None, &data),
            (RecordCompression::Zlib, &zlib),
            (RecordCompression::Zstd, &zstd),
        ] {
            for want in [0, 1, 2, 38, 64, 4096, 100_000, data.len(), data.len() + 10] {
                decompress_record_prefix(compression, stored, want, &mut out).unwrap();
                let n = want.min(data.len());
                assert!(out.len() >= n, "{compression:?} {want}");
                assert_eq!(out[..n], data[..n], "{compression:?} {want}");
            }
        }
        // A zlib stream cut before the wanted bytes is an error; one cut
        // after them still yields the prefix.
        for cut in [0, 1, 2, 5] {
            assert!(
                decompress_record_prefix(RecordCompression::Zlib, &zlib[..cut], 64, &mut out)
                    .is_err(),
                "cut {cut}"
            );
        }
        decompress_record_prefix(
            RecordCompression::Zlib,
            &zlib[..zlib.len() / 2],
            64,
            &mut out,
        )
        .unwrap();
        assert_eq!(out[..64], data[..64]);
        assert!(
            decompress_record_prefix(
                RecordCompression::Zlib,
                &zlib[..zlib.len() / 2],
                data.len(),
                &mut out
            )
            .is_err()
        );
    }

    #[test]
    fn own_svb_zd_matches_svb_crate() {
        let samples: Vec<i16> = [0, 1, -1, 300, -300, i16::MAX, i16::MIN, 5, 5, 5, 70_00]
            .into_iter()
            .cycle()
            .take(1001)
            .collect();
        let encoded = svb::encode_svbzd(&samples);
        let mut ours = Vec::new();
        svb_zd::decode(&encoded, samples.len(), &mut ours).unwrap();
        assert_eq!(ours, samples);
    }

    #[test]
    fn fused_decoder_matches_oracle_and_survives_truncation() {
        let samples: Vec<i16> = (0..2003)
            .map(|i: i32| ((i * 7919) % 65_536 - 32_768) as i16)
            .collect();
        let mut svb_zd_payload = (samples.len() as u32).to_le_bytes().to_vec();
        svb_zd_payload.extend(svb::encode_svbzd(&samples));
        let mut oracle = Vec::new();
        svb_zd::decode(&svb_zd_payload[4..], samples.len(), &mut oracle).unwrap();
        let mut out = Vec::new();
        decode_signal(SignalCompression::SvbZd, &svb_zd_payload, &mut out).unwrap();
        assert_eq!(out, oracle);
        assert_eq!(out, samples);

        let ex_zd_payload = svb::encode_exzd(&samples);
        for (compression, payload) in [
            (SignalCompression::SvbZd, &svb_zd_payload),
            (SignalCompression::ExZd, &ex_zd_payload),
        ] {
            for cut in 0..payload.len() {
                out.clear();
                assert!(
                    decode_signal(compression, &payload[..cut], &mut out).is_err(),
                    "{compression:?} cut at {cut} of {}",
                    payload.len()
                );
            }
        }
    }

    #[test]
    fn rejects_truncated_payloads() {
        let mut out = Vec::new();
        assert!(matches!(
            decode_signal(SignalCompression::SvbZd, &[4, 0], &mut out),
            Err(CodecError::TruncatedSignal)
        ));
        assert!(matches!(
            decode_signal(SignalCompression::ExZd, &[1, 0, 0], &mut out),
            Err(CodecError::UnsupportedExZdVersion(1))
        ));
    }
}
