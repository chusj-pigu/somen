use std::error::Error;
use std::fmt::{Display, Formatter};

mod vbz_fused;

/// A POD5 VBZ payload is a Zstandard frame containing delta/zigzag SVB16.
/// Its sample count is stored separately in the POD5 signal table.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum VendorError {
    MissingSampleCount,
    InvalidZstd,
    InvalidSignal,
    SampleCountTooLarge,
    /// Bytes after the last Zstandard frame are neither a Zstandard frame
    /// nor a skippable frame. libzstd (and therefore pod5) rejects these.
    TrailingData,
}

impl Display for VendorError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingSampleCount => {
                write!(f, "POD5 VBZ decoding requires the signal sample count")
            }
            Self::InvalidZstd => write!(f, "invalid Zstandard signal frame"),
            Self::InvalidSignal => write!(f, "invalid SVB16 signal payload"),
            Self::SampleCountTooLarge => write!(f, "signal sample count is too large"),
            Self::TrailingData => write!(f, "trailing bytes after Zstandard signal frame"),
        }
    }
}
impl Error for VendorError {}

/// The legacy interface cannot decode POD5 VBZ without the sample count.
pub fn decode(_data: &[u8]) -> Result<Vec<i16>, VendorError> {
    Err(VendorError::MissingSampleCount)
}

thread_local! {
    // Reusing one libzstd context per thread avoids a context allocation per
    // signal row. libzstd matches the reference pod5 decoder exactly.
    static DCTX: std::cell::RefCell<zstd::zstd_safe::DCtx<'static>> =
        std::cell::RefCell::new(zstd::zstd_safe::DCtx::create());
    // Decompressed SVB16 bytes, reused across rows so each row neither
    // allocates nor zero-fills its buffer (somen-8qt).
    static PAYLOAD: std::cell::RefCell<(Vec<u8>, Vec<u8>)> =
        const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
}

/// `ZSTD_error_dstSize_tooSmall`, returned when a frame exceeds the bound.
const DST_TOO_SMALL: usize = (-70isize) as usize;

const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

fn is_skippable_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[0] & 0xf0 == 0x50 && bytes[1..4] == [0x2a, 0x4d, 0x18]
}

/// Decode a POD5 VBZ frame using the corresponding signal table sample count.
///
/// Matches libzstd `ZSTD_decompress`, which pod5 uses: concatenated
/// Zstandard frames are decoded and joined, skippable frames are ignored,
/// and any other trailing bytes are rejected with [`VendorError::TrailingData`].
/// The total decompressed size stays bounded by the sample count.
pub fn decode_with_count(data: &[u8], n: usize) -> Result<Vec<i16>, VendorError> {
    let max_len = n
        .checked_mul(2)
        .and_then(|v| v.checked_add(n.div_ceil(8)))
        .ok_or(VendorError::SampleCountTooLarge)?;
    PAYLOAD.with_borrow_mut(|(payload, extra)| {
        decompress(data, max_len, payload, extra)?;
        let mut out = Vec::new();
        out.try_reserve_exact(n)
            .map_err(|_| VendorError::SampleCountTooLarge)?;
        decode_svb16(payload, n, &mut out)?;
        Ok(out)
    })
}

/// Decompresses every Zstandard frame of `data` into `payload`, which ends
/// up holding at most `max_len` bytes.
fn decompress(
    data: &[u8],
    max_len: usize,
    payload: &mut Vec<u8>,
    extra: &mut Vec<u8>,
) -> Result<(), VendorError> {
    // One spare byte lets an oversized frame be detected instead of truncated.
    let bound = max_len + 1;
    payload.clear();
    payload
        .try_reserve_exact(bound)
        .map_err(|_| VendorError::SampleCountTooLarge)?;
    let mut input = data;
    let mut frames = 0usize;
    loop {
        if is_skippable_magic(input) {
            let len = input.get(4..8).ok_or(VendorError::InvalidZstd)?;
            let len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
            input = input
                .get(8..)
                .and_then(|rest| rest.get(len..))
                .ok_or(VendorError::InvalidZstd)?;
        } else if input.starts_with(&ZSTD_MAGIC) || frames == 0 {
            let frame_len = zstd::zstd_safe::find_frame_compressed_size(input)
                .map_err(|_| VendorError::InvalidZstd)?;
            let (frame, rest) = input.split_at(frame_len);
            // libzstd writes into the vector's spare capacity, so nothing is
            // zero-filled first. Later frames (rare) go through `extra`.
            let room = bound - payload.len();
            let target = if frames == 0 {
                &mut *payload
            } else {
                &mut *extra
            };
            if frames > 0 {
                target.clear();
                target
                    .try_reserve_exact(room)
                    .map_err(|_| VendorError::SampleCountTooLarge)?;
            }
            DCTX.with(|dctx| dctx.borrow_mut().decompress(target, frame))
                .map_err(|code| {
                    if code == DST_TOO_SMALL {
                        VendorError::InvalidSignal
                    } else {
                        VendorError::InvalidZstd
                    }
                })?;
            if frames > 0 {
                payload.extend_from_slice(extra);
            }
            if payload.len() > max_len {
                return Err(VendorError::InvalidSignal);
            }
            input = rest;
            frames += 1;
        } else {
            return Err(VendorError::TrailingData);
        }
        if input.is_empty() {
            break;
        }
    }
    if frames == 0 {
        return Err(VendorError::InvalidZstd);
    }
    Ok(())
}

/// Decodes `n` delta/zigzag SVB16 samples with `svb`'s fused SIMD decoder.
///
/// The payload must be exactly the control bytes plus the value bytes they
/// describe, as the reference decoder requires: one byte per sample plus
/// one more for each set control bit. Control bits past `n` are ignored.
fn decode_svb16(payload: &[u8], n: usize, out: &mut Vec<i16>) -> Result<(), VendorError> {
    let ctrl_len = n.div_ceil(8);
    let ctrl = payload.get(..ctrl_len).ok_or(VendorError::InvalidSignal)?;
    let mut wide: usize = ctrl.iter().map(|b| b.count_ones() as usize).sum();
    if !n.is_multiple_of(8) {
        wide -= (ctrl[ctrl_len - 1] >> (n % 8)).count_ones() as usize;
    }
    if payload.len() != ctrl_len + n + wide {
        return Err(VendorError::InvalidSignal);
    }
    svb::decode_vbz_fused_into(payload, n, out).map_err(|_| VendorError::InvalidSignal)
}

/// Encode samples as a POD5-compatible Zstandard-wrapped SVB16 stream.
pub fn encode(data: &[i16]) -> Vec<u8> {
    let payload = vbz_fused::encode(data);
    // POD5's reference decoder requires the Zstandard frame content size.
    // `ruzstd`'s streaming encoder omits it, whereas this one-shot API includes it.
    zstd::bulk::compress(&payload, 1).expect("in-memory Zstandard compression failed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_official_pod5_reference_vector() {
        // Generated by pod5 0.3.36 vbz_compress_signal for these six values.
        let frame = [
            0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x08, 0x41, 0x00, 0x00, 0x10, 0x00, 0x01, 0x04, 0xfe,
            0x00, 0xff, 0x01,
        ];
        assert_eq!(
            decode_with_count(&frame, 6).unwrap(),
            [0, -1, 1, 128, i16::MIN, i16::MAX]
        );
        let encoded = encode(&[0, -1, 1, 128, i16::MIN, i16::MAX]);
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(&encoded).unwrap(),
            Some(8)
        );
    }

    #[test]
    fn zstd_wrapped_svb_round_trip() {
        for samples in [&[][..], &[0, -1, 1, 128, i16::MIN, i16::MAX][..]] {
            let encoded = encode(samples);
            assert_eq!(&encoded[..4], &[0x28, 0xb5, 0x2f, 0xfd]);
            assert_eq!(decode_with_count(&encoded, samples.len()).unwrap(), samples);
        }
    }

    // Generated by pod5 0.3.36 vbz_compress_signal (numpy default_rng(7)
    // integers, with the first three values forced to 0, MIN, MAX).
    const RANDOM_SAMPLES: [i16; 40] = [
        0, -32768, 32767, 8197, -5484, 12069, 19899, 26030, 31073, 5129, -10658, 18066, -22719,
        21865, -21078, -18010, -11964, -29130, 12952, -13098, -22733, -14087, -19754, 24480, 11375,
        27040, -28379, -32424, -31012, -15, -31090, 21051, -26275, -24155, 15864, 19467, -18144,
        -24965, 5574, -2103,
    ];
    const RANDOM_FRAME: &str = "28b52ffd2053990200faffffffff00ffff01f3bfe16a22892c3de62f6627afca557b68e05ec1afa382b0f8173c2f1b863bb783cb454b8c43452c6ba66166627a0a4f991f080b2af2c5f2a568448e901059c7261c2ada493596eef93b";

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn decodes_second_official_pod5_reference_vector() {
        let frame = unhex(RANDOM_FRAME);
        assert_eq!(
            decode_with_count(&frame, RANDOM_SAMPLES.len()).unwrap(),
            RANDOM_SAMPLES
        );
        // Byte-identical to pod5's encoder, so pod5 decodes our output too.
        assert_eq!(encode(&RANDOM_SAMPLES), frame);
        assert_eq!(
            decode_with_count(&encode(&RANDOM_SAMPLES), 40).unwrap(),
            RANDOM_SAMPLES
        );
    }

    /// Small deterministic xorshift generator so tests need no extra deps.
    fn seeded(len: usize, seed: u64, small: bool) -> Vec<i16> {
        let mut s = seed;
        let mut acc = 0i16;
        (0..len)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                if small {
                    acc = acc.wrapping_add((s % 41) as i16 - 20);
                    acc
                } else {
                    s as i16
                }
            })
            .collect()
    }

    #[test]
    fn encoder_output_interops_with_libzstd_and_scalar_svb() {
        let mut cases: Vec<Vec<i16>> = vec![
            vec![],
            vec![0],
            vec![i16::MIN],
            vec![i16::MAX],
            vec![-1],
            vec![i16::MIN, i16::MAX, i16::MIN, i16::MAX],
            vec![i16::MAX; 17],
            vec![0; 9],
            RANDOM_SAMPLES.to_vec(),
        ];
        for (seed, len) in [(1u64, 1000usize), (2, 65_537), (3, 4096)] {
            cases.push(seeded(len, seed, false));
            cases.push(seeded(len, seed, true));
        }
        for samples in cases {
            let payload_len = vbz_fused::encode(&samples).len();
            let encoded = encode(&samples);
            assert_eq!(
                zstd::zstd_safe::get_frame_content_size(&encoded).unwrap(),
                Some(payload_len as u64),
            );
            let raw = zstd::bulk::decompress(&encoded, payload_len).unwrap();
            let mut scalar = Vec::new();
            vbz_fused::decode_into(&raw, samples.len(), &mut scalar).unwrap();
            assert_eq!(scalar, samples);
            assert_eq!(decode_with_count(&encoded, samples.len()).unwrap(), samples);
        }
    }

    /// The SIMD path accepts and rejects exactly what the scalar decoder
    /// (the previous implementation) does, with the same output.
    #[test]
    fn svb_simd_matches_scalar_on_valid_and_damaged_payloads() {
        for (len, seed, small) in [
            (0, 1, true),
            (1, 2, false),
            (7, 3, true),
            (8, 4, false),
            (9, 5, true),
            (1000, 6, false),
            (4099, 7, true),
            (102_400, 8, false),
        ] {
            let samples = seeded(len, seed, small);
            let payload = vbz_fused::encode(&samples);
            let mut variants = vec![payload.clone()];
            for cut in [1usize, 2, 3] {
                if payload.len() >= cut {
                    variants.push(payload[..payload.len() - cut].to_vec());
                }
            }
            let mut longer = payload.clone();
            longer.push(0);
            variants.push(longer);
            if len % 8 != 0 {
                // Control bits past `n` are padding and must be ignored.
                let mut padded = payload.clone();
                padded[len.div_ceil(8) - 1] |= 0x80;
                variants.push(padded);
            }
            for (i, variant) in variants.iter().enumerate() {
                let mut scalar = Vec::new();
                let scalar_ok = vbz_fused::decode_into(variant, len, &mut scalar).is_ok();
                let mut simd = Vec::new();
                let simd_ok = decode_svb16(variant, len, &mut simd).is_ok();
                assert_eq!(simd_ok, scalar_ok, "len {len} variant {i}");
                if simd_ok {
                    assert_eq!(simd, scalar, "len {len} variant {i}");
                }
            }
            let mut simd = Vec::new();
            decode_svb16(&payload, len, &mut simd).unwrap();
            assert_eq!(simd, samples);
        }
    }

    #[test]
    fn concatenated_frames_are_decoded_like_libzstd() {
        let (a, b) = ([1i16, 2, 3], [9i16; 10]);
        // Each frame holds an independent SVB stream, so concatenating payloads
        // is not a valid single signal; split one payload across two frames.
        let payload = vbz_fused::encode(&[a.as_slice(), b.as_slice()].concat());
        let (p1, p2) = payload.split_at(3);
        let mut data = zstd::bulk::compress(p1, 1).unwrap();
        data.extend(zstd::bulk::compress(p2, 1).unwrap());
        assert_eq!(
            zstd::bulk::decompress(&data, payload.len()).unwrap(),
            payload
        );
        assert_eq!(
            decode_with_count(&data, 13).unwrap(),
            [a.as_slice(), b.as_slice()].concat()
        );
        // As in pod5, a second whole signal frame makes the payload invalid.
        let mut twice = encode(&a);
        twice.extend(encode(&a));
        assert_eq!(
            decode_with_count(&twice, 3),
            Err(VendorError::InvalidSignal)
        );
        assert_eq!(
            decode_with_count(&twice, 6),
            Err(VendorError::InvalidSignal)
        );
    }

    #[test]
    fn concatenated_frames_respect_size_bound() {
        let one = encode(&[i16::MAX; 64]);
        let data: Vec<u8> = (0..1000).flat_map(|_| one.iter().copied()).collect();
        assert_eq!(
            decode_with_count(&data, 64),
            Err(VendorError::InvalidSignal)
        );
    }

    #[test]
    fn skippable_frames_are_ignored() {
        let samples = [0, -1, 1, 128, i16::MIN, i16::MAX];
        let skip = [0x50, 0x2a, 0x4d, 0x18, 4, 0, 0, 0, b'a', b'b', b'c', b'd'];
        let mut data = encode(&samples);
        data.extend(skip);
        assert_eq!(decode_with_count(&data, 6).unwrap(), samples);
        let leading: Vec<u8> = skip.iter().copied().chain(encode(&samples)).collect();
        assert_eq!(decode_with_count(&leading, 6).unwrap(), samples);
        let mut truncated = encode(&samples);
        truncated.extend(&skip[..10]);
        assert_eq!(
            decode_with_count(&truncated, 6),
            Err(VendorError::InvalidZstd)
        );
        assert_eq!(decode_with_count(&skip, 0), Err(VendorError::InvalidZstd));
    }

    #[test]
    fn checksummed_frames_are_fully_consumed() {
        let samples = [5i16, -5, 300];
        let mut c = zstd::bulk::Compressor::new(1).unwrap();
        c.include_checksum(true).unwrap();
        let frame = c.compress(&vbz_fused::encode(&samples)).unwrap();
        let mut data = frame.clone();
        data.extend([0x50, 0x2a, 0x4d, 0x18, 0, 0, 0, 0]);
        assert_eq!(decode_with_count(&data, 3).unwrap(), samples);
    }

    #[test]
    fn trailing_garbage_is_rejected() {
        let mut data = encode(&[1, 2, 3]);
        data.extend([1, 2, 3]);
        assert!(zstd::bulk::decompress(&data, 64).is_err());
        assert_eq!(decode_with_count(&data, 3), Err(VendorError::TrailingData));
    }

    #[test]
    fn rejects_missing_count_and_invalid_payloads() {
        assert_eq!(decode(&[]), Err(VendorError::MissingSampleCount));
        assert_eq!(decode_with_count(&[], 1), Err(VendorError::InvalidZstd));
        let short = ruzstd::encoding::compress_to_vec(
            &[0u8][..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        assert_eq!(
            decode_with_count(&short, 1),
            Err(VendorError::InvalidSignal)
        );
        let too_long = ruzstd::encoding::compress_to_vec(
            &[0u8; 4][..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        assert_eq!(
            decode_with_count(&too_long, 1),
            Err(VendorError::InvalidSignal)
        );
    }
}
