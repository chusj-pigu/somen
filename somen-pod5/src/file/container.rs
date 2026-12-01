//! Parsing of the POD5 container layout.
//!
//! A POD5 file is a sequence of sections framed as follows:
//!
//! ```text
//! signature (8) | section marker (16) | embedded Arrow IPC files ...
//! | "FOOTER\0\0" (8) | footer flatbuffer | footer length (i64 LE)
//! | section marker (16) | signature (8)
//! ```
//!
//! The footer flatbuffer lists the byte ranges of the embedded tables.
//! Every offset and length read here is untrusted and is validated before use.

// standard
use std::fmt::{self, Display, Formatter};
// local
use crate::io::{
    flatbuffer::{ContentType, Format, footer::Footer},
    mmap::ByteRange,
};

/// The 8-byte signature at the start and end of every POD5 file.
pub(crate) const SIGNATURE: [u8; 8] = [0x8b, b'P', b'O', b'D', b'\r', b'\n', 0x1a, b'\n'];

/// The magic preceding the footer flatbuffer.
const FOOTER_MAGIC: [u8; 8] = *b"FOOTER\0\0";

const SECTION_MARKER_LEN: usize = 16;

/// Bytes after the footer flatbuffer: length, section marker, signature.
const TRAILER_LEN: usize = 8 + SECTION_MARKER_LEN + SIGNATURE.len();

/// Bytes before the first embedded file: signature and section marker.
const HEADER_LEN: usize = SIGNATURE.len() + SECTION_MARKER_LEN;

/// A structural problem with the POD5 container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerError {
    /// The file is shorter than the minimal POD5 framing.
    TooSmall(usize),
    /// The leading or trailing signature is missing.
    BadSignature,
    /// The leading and trailing section markers differ.
    SectionMarkerMismatch,
    /// The footer length is negative or exceeds the file.
    BadFooterLength(i64),
    /// The `FOOTER` magic is missing before the footer.
    MissingFooterMagic,
    /// The footer flatbuffer failed verification.
    InvalidFooter(String),
    /// A required footer string field is absent.
    MissingFooterField(&'static str),
    /// An embedded file has an invalid byte range.
    BadEmbeddedRange { offset: i64, length: i64 },
    /// An embedded table uses an unsupported format.
    UnsupportedFormat(i16),
    /// A required table appears more than once.
    DuplicateTable(&'static str),
    /// A required table is absent.
    MissingTable(&'static str),
}

impl Display for ContainerError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooSmall(len) => write!(f, "file of {len} bytes is too small to be POD5"),
            Self::BadSignature => f.write_str("missing POD5 signature"),
            Self::SectionMarkerMismatch => {
                f.write_str("leading and trailing section markers differ")
            }
            Self::BadFooterLength(len) => write!(f, "invalid footer length {len}"),
            Self::MissingFooterMagic => f.write_str("missing FOOTER magic"),
            Self::InvalidFooter(e) => write!(f, "invalid footer flatbuffer: {e}"),
            Self::MissingFooterField(name) => write!(f, "footer is missing {name}"),
            Self::BadEmbeddedRange { offset, length } => {
                write!(
                    f,
                    "embedded file range (offset {offset}, length {length}) is invalid"
                )
            }
            Self::UnsupportedFormat(format) => {
                write!(f, "unsupported embedded file format {format}")
            }
            Self::DuplicateTable(name) => write!(f, "duplicate {name} table"),
            Self::MissingTable(name) => write!(f, "missing {name} table"),
        }
    }
}

impl std::error::Error for ContainerError {}

/// The validated layout of a POD5 file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) run_info: ByteRange,
    pub(crate) read: ByteRange,
    pub(crate) signal: ByteRange,
    pub(crate) file_identifier: String,
    pub(crate) software: String,
    pub(crate) pod5_version: String,
}

/// Parses and validates the container framing and footer of `bytes`.
pub(crate) fn parse(bytes: &[u8]) -> Result<Layout, ContainerError> {
    let len = bytes.len();
    if len < HEADER_LEN + FOOTER_MAGIC.len() + TRAILER_LEN {
        return Err(ContainerError::TooSmall(len));
    }
    if bytes[..SIGNATURE.len()] != SIGNATURE || bytes[len - SIGNATURE.len()..] != SIGNATURE {
        return Err(ContainerError::BadSignature);
    }
    let leading_marker = &bytes[SIGNATURE.len()..HEADER_LEN];
    let trailing_marker = &bytes[len - SIGNATURE.len() - SECTION_MARKER_LEN..len - SIGNATURE.len()];
    if leading_marker != trailing_marker {
        return Err(ContainerError::SectionMarkerMismatch);
    }

    let footer_end = len - TRAILER_LEN;
    let raw_footer_len = i64::from_le_bytes(
        bytes[footer_end..footer_end + 8]
            .try_into()
            .expect("slice of length 8"),
    );
    let footer_start = usize::try_from(raw_footer_len)
        .ok()
        .and_then(|footer_len| footer_end.checked_sub(footer_len))
        .filter(|&start| start >= HEADER_LEN + FOOTER_MAGIC.len())
        .ok_or(ContainerError::BadFooterLength(raw_footer_len))?;
    let magic_start = footer_start - FOOTER_MAGIC.len();
    if bytes[magic_start..footer_start] != FOOTER_MAGIC {
        return Err(ContainerError::MissingFooterMagic);
    }

    let footer = flatbuffers::root::<Footer>(&bytes[footer_start..footer_end])
        .map_err(|e| ContainerError::InvalidFooter(e.to_string()))?;
    let field = |value: Option<&str>, name| {
        value
            .map(str::to_owned)
            .ok_or(ContainerError::MissingFooterField(name))
    };
    let file_identifier = field(footer.file_identifier(), "file_identifier")?;
    let software = field(footer.software(), "software")?;
    let pod5_version = field(footer.pod5_version(), "pod5_version")?;

    let mut run_info = None;
    let mut read = None;
    let mut signal = None;
    for embedded in footer
        .contents()
        .ok_or(ContainerError::MissingFooterField("contents"))?
    {
        let (offset, length) = (embedded.offset(), embedded.length());
        let range = usize::try_from(offset)
            .ok()
            .zip(usize::try_from(length).ok())
            .filter(|&(start, size)| {
                start >= HEADER_LEN
                    && start
                        .checked_add(size)
                        .is_some_and(|end| end <= magic_start)
            })
            .map(|(start, size)| ByteRange::new(start, size))
            .ok_or(ContainerError::BadEmbeddedRange { offset, length })?;
        let (slot, name) = match embedded.content_type() {
            ContentType::RunInfoTable => (&mut run_info, "run_info"),
            ContentType::ReadsTable => (&mut read, "read"),
            ContentType::SignalTable => (&mut signal, "signal"),
            // Indexes are optional and not used by this reader.
            _ => continue,
        };
        if embedded.format() != Format::FeatherV2 {
            return Err(ContainerError::UnsupportedFormat(embedded.format().0));
        }
        if slot.replace(range).is_some() {
            return Err(ContainerError::DuplicateTable(name));
        }
    }

    Ok(Layout {
        run_info: run_info.ok_or(ContainerError::MissingTable("run_info"))?,
        read: read.ok_or(ContainerError::MissingTable("read"))?,
        signal: signal.ok_or(ContainerError::MissingTable("signal"))?,
        file_identifier,
        software,
        pod5_version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VBZ: &[u8] = include_bytes!("../../tests/fixtures/real-vbz.pod5");
    const RAW: &[u8] = include_bytes!("../../tests/fixtures/real-uncompressed.pod5");

    #[test]
    fn parses_real_fixtures() {
        for bytes in [VBZ, RAW] {
            let layout = parse(bytes).unwrap();
            assert_eq!(layout.pod5_version, "0.3.36");
            assert_eq!(layout.file_identifier.len(), 36);
            for range in [layout.run_info, layout.read, layout.signal] {
                let table = &bytes[range.start()..range.start() + range.length()];
                assert_eq!(&table[..6], b"ARROW1");
                assert_eq!(&table[table.len() - 6..], b"ARROW1");
            }
        }
    }

    #[test]
    fn every_truncation_is_rejected_without_panicking() {
        for len in 0..VBZ.len() {
            assert!(parse(&VBZ[..len]).is_err(), "prefix of {len} bytes parsed");
        }
    }

    #[test]
    fn rejects_framing_corruption() {
        let mut bytes = VBZ.to_vec();
        bytes[0] ^= 0xff;
        assert_eq!(parse(&bytes), Err(ContainerError::BadSignature));

        let mut bytes = VBZ.to_vec();
        bytes[SIGNATURE.len()] ^= 0xff;
        assert_eq!(parse(&bytes), Err(ContainerError::SectionMarkerMismatch));

        for footer_len in [-1i64, i64::MAX, VBZ.len() as i64] {
            let mut bytes = VBZ.to_vec();
            let at = bytes.len() - TRAILER_LEN;
            bytes[at..at + 8].copy_from_slice(&footer_len.to_le_bytes());
            assert_eq!(
                parse(&bytes),
                Err(ContainerError::BadFooterLength(footer_len))
            );
        }
    }

    #[test]
    fn corrupted_footer_bytes_never_panic() {
        let footer_region = VBZ.len() - TRAILER_LEN - 300..VBZ.len() - TRAILER_LEN;
        for at in footer_region {
            for flip in [0x01, 0x80, 0xff] {
                let mut bytes = VBZ.to_vec();
                bytes[at] ^= flip;
                let _ = parse(&bytes);
            }
        }
    }
}
