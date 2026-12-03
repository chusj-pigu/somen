//! SLOW5 and BLOW5 header prefixes.
//!
//! A BLOW5 file starts with a fixed 68-byte binary prefix, then the header
//! text:
//!
//! ```text
//! offset  size  field
//!      0     6  magic "BLOW5\x01"
//!      6     3  version major, minor, patch
//!      9     1  record compression (0 none, 1 zlib, 2 zstd)
//!     10     4  number of read groups (u32 le)
//!     14     1  signal compression (0 none, 1 svb-zd, 2 ex-zd), version >= 0.2.0
//!  15-63        reserved, zero
//!     64     4  header text length (u32 le)
//!     68     n  header text: the SLOW5 header without its #slow5_version and
//!               #num_read_groups lines (@attribute lines, then #types, #names)
//! ```
//!
//! A SLOW5 file starts with `#slow5_version\t<x.y.z>` and
//! `#num_read_groups\t<n>` lines. SLOW5 is never compressed.
//!
//! All BLOW5 multi-byte numbers are little-endian. Layout checked against
//! slow5lib 1.5.0 (`slow5_defs.h`, `slow5_press.c`, `slow5.c`) and the
//! SLOW5 v1.0.0 specification.

use std::{error, fmt, io};

/// BLOW5 magic number.
pub const BLOW5_MAGIC: &[u8; 6] = b"BLOW5\x01";
/// Marker that ends a BLOW5 file, after the last record.
pub const BLOW5_EOF: &[u8; 5] = b"5WOLB";
/// Length of the fixed BLOW5 prefix, up to the start of the header text.
pub const BLOW5_PREFIX_LEN: usize = 68;

/// A SLOW5 format version.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Version {
    /// Major version.
    pub major: u8,
    /// Minor version.
    pub minor: u8,
    /// Patch version.
    pub patch: u8,
}

impl Version {
    /// Newest file version slow5lib reads. The spec document is 1.0.0 while
    /// slow5lib writes 0.2.0 and treats the two as equal.
    pub const MAX_SUPPORTED: Version = Version {
        major: 1,
        minor: 0,
        patch: 0,
    };

    /// File version slow5lib writes, and so the one somen will write.
    pub const WRITE: Version = Version {
        major: 0,
        minor: 2,
        patch: 0,
    };

    /// First version with the signal compression byte.
    pub const SIGNAL_COMPRESSION: Version = Version {
        major: 0,
        minor: 2,
        patch: 0,
    };

    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().splitn(3, '.').map(str::parse::<u8>);
        Some(Self {
            major: parts.next()?.ok()?,
            minor: parts.next()?.ok()?,
            patch: parts.next()?.ok()?,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Compression of each whole BLOW5 record.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RecordCompression {
    /// Uncompressed.
    #[default]
    None,
    /// zlib (DEFLATE), the slow5tools default.
    Zlib,
    /// Zstandard.
    Zstd,
}

impl RecordCompression {
    /// Decodes the header byte. slow5lib's developer-only value 250 is
    /// rejected like any unknown byte.
    fn from_byte(byte: u8) -> Result<Self, HeaderError> {
        match byte {
            0 => Ok(Self::None),
            1 => Ok(Self::Zlib),
            2 => Ok(Self::Zstd),
            other => Err(HeaderError::UnknownRecordCompression(other)),
        }
    }

    /// slow5tools name.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Zlib => "zlib",
            Self::Zstd => "zstd",
        }
    }
}

/// Compression of the raw signal inside a BLOW5 record.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SignalCompression {
    /// Uncompressed little-endian i16 samples.
    #[default]
    None,
    /// Samples widened to i32, zig-zag delta coded from 0, then 32-bit
    /// classic StreamVByte, prefixed by the u32 sample count. Not the same
    /// bytes as POD5's VBZ, which uses 16-bit StreamVByte.
    ///
    /// With any signal compression, a record's stored `len_raw_signal` is
    /// the compressed length in bytes, not the sample count.
    SvbZd,
    /// Exception coding over zig-zag deltas (slow5lib 1.3+). Lossless itself;
    /// slow5tools can apply lossy bit reduction before it.
    ExZd,
}

impl SignalCompression {
    /// Decodes the header byte. slow5lib's developer-only values 250 and
    /// 251 are rejected like any unknown byte.
    fn from_byte(byte: u8) -> Result<Self, HeaderError> {
        match byte {
            0 => Ok(Self::None),
            1 => Ok(Self::SvbZd),
            2 => Ok(Self::ExZd),
            other => Err(HeaderError::UnknownSignalCompression(other)),
        }
    }

    /// slow5tools name.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::SvbZd => "svb-zd",
            Self::ExZd => "ex-zd",
        }
    }
}

/// What the start of a SLOW5 or BLOW5 file says about it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Prefix {
    /// Format version.
    pub version: Version,
    /// `true` for BLOW5, `false` for SLOW5 ASCII.
    pub binary: bool,
    /// Number of read groups (runs) described by the header.
    pub read_groups: u32,
    /// Record compression. Always `None` for SLOW5.
    pub record_compression: RecordCompression,
    /// Signal compression. Always `None` for SLOW5.
    pub signal_compression: SignalCompression,
    /// Length of the BLOW5 header text after the prefix. `None` for SLOW5,
    /// whose header ends at the first line not starting with `#` or `@`.
    pub header_text_len: Option<u32>,
}

impl Prefix {
    /// Parses the first bytes of a BLOW5 or SLOW5 file.
    ///
    /// BLOW5 needs [`BLOW5_PREFIX_LEN`] bytes. SLOW5 needs its first two
    /// lines.
    pub fn parse(bytes: &[u8]) -> Result<Self, HeaderError> {
        if bytes.starts_with(BLOW5_MAGIC) {
            Self::parse_blow5(bytes)
        } else if bytes.starts_with(b"#slow5_version") {
            Self::parse_slow5(bytes)
        } else {
            Err(HeaderError::NotSlow5)
        }
    }

    fn parse_blow5(bytes: &[u8]) -> Result<Self, HeaderError> {
        let prefix: &[u8; BLOW5_PREFIX_LEN] = bytes
            .get(..BLOW5_PREFIX_LEN)
            .and_then(|b| b.try_into().ok())
            .ok_or(HeaderError::Truncated)?;
        let version = Version {
            major: prefix[6],
            minor: prefix[7],
            patch: prefix[8],
        };
        check_version(version)?;
        let signal_compression = if version >= Version::SIGNAL_COMPRESSION {
            SignalCompression::from_byte(prefix[14])?
        } else {
            SignalCompression::None
        };
        Ok(Self {
            version,
            binary: true,
            read_groups: u32::from_le_bytes(prefix[10..14].try_into().unwrap()),
            record_compression: RecordCompression::from_byte(prefix[9])?,
            signal_compression,
            header_text_len: Some(u32::from_le_bytes(prefix[64..68].try_into().unwrap())),
        })
    }

    fn parse_slow5(bytes: &[u8]) -> Result<Self, HeaderError> {
        let text = std::str::from_utf8(bytes).unwrap_or_else(|e| {
            // A cut-off read may end mid-character; the header lines we need
            // come before it.
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default()
        });
        let mut lines = text.lines();
        let mut field = |name: &'static str| {
            let line = lines.next().ok_or(HeaderError::Truncated)?;
            line.strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('\t'))
                .ok_or(HeaderError::MissingField(name))
        };
        let version_text = field("#slow5_version")?;
        let version = Version::parse(version_text)
            .ok_or_else(|| HeaderError::BadVersion(version_text.to_owned()))?;
        check_version(version)?;
        let groups_text = field("#num_read_groups")?;
        let read_groups = groups_text
            .trim()
            .parse()
            .map_err(|_| HeaderError::BadReadGroups(groups_text.to_owned()))?;
        Ok(Self {
            version,
            binary: false,
            read_groups,
            record_compression: RecordCompression::None,
            signal_compression: SignalCompression::None,
            header_text_len: None,
        })
    }
}

fn check_version(version: Version) -> Result<(), HeaderError> {
    if version > Version::MAX_SUPPORTED {
        Err(HeaderError::UnsupportedVersion(version))
    } else {
        Ok(())
    }
}

/// Error parsing a SLOW5 or BLOW5 header.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum HeaderError {
    /// The input starts with neither the BLOW5 magic nor `#slow5_version`.
    NotSlow5,
    /// The input ends before the prefix does.
    Truncated,
    /// A required SLOW5 header line is missing or out of order.
    MissingField(&'static str),
    /// The SLOW5 version is not `major.minor.patch`.
    BadVersion(String),
    /// The SLOW5 read group count is not a number.
    BadReadGroups(String),
    /// The file version is newer than [`Version::MAX_SUPPORTED`].
    UnsupportedVersion(Version),
    /// Unknown record compression byte.
    UnknownRecordCompression(u8),
    /// Unknown signal compression byte.
    UnknownSignalCompression(u8),
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSlow5 => f.write_str("not a SLOW5 or BLOW5 file"),
            Self::Truncated => f.write_str("header is truncated"),
            Self::MissingField(name) => write!(f, "missing header line {name}"),
            Self::BadVersion(text) => write!(f, "invalid version {text:?}"),
            Self::BadReadGroups(text) => write!(f, "invalid read group count {text:?}"),
            Self::UnsupportedVersion(v) => write!(
                f,
                "file version {v} is newer than the supported {}",
                Version::MAX_SUPPORTED
            ),
            Self::UnknownRecordCompression(b) => write!(f, "unknown record compression {b}"),
            Self::UnknownSignalCompression(b) => write!(f, "unknown signal compression {b}"),
        }
    }
}

impl error::Error for HeaderError {}

impl From<HeaderError> for io::Error {
    fn from(e: HeaderError) -> Self {
        io::Error::new(io::ErrorKind::InvalidData, e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blow5_prefix(version: [u8; 3], record: u8, signal: u8, groups: u32) -> Vec<u8> {
        let mut bytes = Vec::from(&BLOW5_MAGIC[..]);
        bytes.extend(version);
        bytes.push(record);
        bytes.extend(groups.to_le_bytes());
        bytes.push(signal);
        bytes.resize(64, 0);
        bytes.extend(123u32.to_le_bytes());
        bytes
    }

    #[test]
    fn parses_blow5_prefix() {
        let prefix = Prefix::parse(&blow5_prefix([0, 2, 0], 1, 1, 3)).unwrap();
        assert_eq!(prefix.version.to_string(), "0.2.0");
        assert!(prefix.binary);
        assert_eq!(prefix.read_groups, 3);
        assert_eq!(prefix.record_compression, RecordCompression::Zlib);
        assert_eq!(prefix.signal_compression, SignalCompression::SvbZd);
        assert_eq!(prefix.header_text_len, Some(123));
    }

    #[test]
    fn ignores_signal_byte_before_0_2_0() {
        let prefix = Prefix::parse(&blow5_prefix([0, 1, 0], 2, 7, 1)).unwrap();
        assert_eq!(prefix.record_compression, RecordCompression::Zstd);
        assert_eq!(prefix.signal_compression, SignalCompression::None);
    }

    #[test]
    fn accepts_spec_version_1_0_0_and_rejects_newer() {
        let prefix = Prefix::parse(&blow5_prefix([1, 0, 0], 2, 2, 1)).unwrap();
        assert_eq!(prefix.signal_compression, SignalCompression::ExZd);
        let newer = Version {
            major: 1,
            minor: 1,
            patch: 0,
        };
        assert_eq!(
            Prefix::parse(&blow5_prefix([1, 1, 0], 0, 0, 1)),
            Err(HeaderError::UnsupportedVersion(newer))
        );
        assert_eq!(
            Prefix::parse(b"#slow5_version\t2.0.0\n#num_read_groups\t1\n"),
            Err(HeaderError::UnsupportedVersion(Version {
                major: 2,
                minor: 0,
                patch: 0
            }))
        );
    }

    #[test]
    fn rejects_developer_only_compression_bytes() {
        assert_eq!(
            Prefix::parse(&blow5_prefix([0, 2, 0], 250, 0, 1)),
            Err(HeaderError::UnknownRecordCompression(250))
        );
        assert_eq!(
            Prefix::parse(&blow5_prefix([0, 2, 0], 0, 251, 1)),
            Err(HeaderError::UnknownSignalCompression(251))
        );
    }

    #[test]
    fn rejects_bad_blow5() {
        let bytes = blow5_prefix([0, 2, 0], 9, 0, 1);
        assert_eq!(
            Prefix::parse(&bytes),
            Err(HeaderError::UnknownRecordCompression(9))
        );
        assert_eq!(Prefix::parse(&bytes[..40]), Err(HeaderError::Truncated));
        assert_eq!(Prefix::parse(b"\x89HDF"), Err(HeaderError::NotSlow5));
    }

    #[test]
    fn parses_slow5_header_lines() {
        let text = b"#slow5_version\t0.2.0\n#num_read_groups\t2\n@asic_id\ta\tb\n";
        let prefix = Prefix::parse(text).unwrap();
        assert!(!prefix.binary);
        assert_eq!(prefix.read_groups, 2);
        assert_eq!(prefix.header_text_len, None);
    }

    #[test]
    fn rejects_bad_slow5() {
        assert_eq!(
            Prefix::parse(b"#slow5_version\t0.2\n#num_read_groups\t1\n"),
            Err(HeaderError::BadVersion("0.2".into()))
        );
        assert_eq!(
            Prefix::parse(b"#slow5_version\t0.2.0\n@asic_id\ta\n"),
            Err(HeaderError::MissingField("#num_read_groups"))
        );
        assert_eq!(
            Prefix::parse(b"#slow5_version\t0.2.0\n"),
            Err(HeaderError::Truncated)
        );
    }
}
