//! Raw signal format detection.

use std::{
    error, fmt,
    fs::File,
    io::{self, Read},
    path::Path,
};

/// A nanopore raw signal file format.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum Format {
    /// POD5, ONT's current format: Arrow IPC tables in a signed container.
    Pod5,
    /// BLOW5, the binary form of SLOW5.
    Blow5,
    /// SLOW5 ASCII: tab-separated text.
    Slow5,
    /// FAST5, ONT's legacy HDF5-based format. Recognised by the HDF5
    /// signature, so any HDF5 file is reported as FAST5.
    Fast5,
}

/// POD5 container signature (8 bytes, PNG-style).
const POD5_SIGNATURE: &[u8] = b"\x8bPOD\r\n\x1a\n";
/// BLOW5 magic number.
const BLOW5_MAGIC: &[u8] = b"BLOW5\x01";
/// First header line of a SLOW5 ASCII file.
const SLOW5_MAGIC: &[u8] = b"#slow5_version";
/// HDF5 superblock signature.
const HDF5_SIGNATURE: &[u8] = b"\x89HDF\r\n\x1a\n";

impl Format {
    /// Bytes needed by [`Format::detect`].
    pub const DETECT_LEN: usize = 14;

    /// Every format, in detection order.
    pub const ALL: [Format; 4] = [Format::Pod5, Format::Blow5, Format::Slow5, Format::Fast5];

    /// Detects the format from the first bytes of a file.
    ///
    /// Pass at least [`Format::DETECT_LEN`] bytes. Returns `None` for
    /// unrecognised or too-short input.
    ///
    /// HDF5 allows a user block before the superblock, which moves the
    /// signature to offset 512, 1024, 2048 and so on. FAST5 files written by
    /// ONT software have no user block, so only offset 0 is checked.
    pub fn detect(prefix: &[u8]) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|format| prefix.starts_with(format.magic()))
    }

    /// Detects the format of the file at `path` from its first bytes.
    pub fn detect_path(path: impl AsRef<Path>) -> Result<Self, DetectError> {
        let mut prefix = Vec::with_capacity(Self::DETECT_LEN);
        File::open(path.as_ref())?
            .take(Self::DETECT_LEN as u64)
            .read_to_end(&mut prefix)?;
        Self::detect(&prefix).ok_or(DetectError::Unknown)
    }

    /// Guesses the format from a file name extension. Detection from content
    /// with [`Format::detect`] is authoritative.
    pub fn from_extension(path: impl AsRef<Path>) -> Option<Self> {
        let ext = path.as_ref().extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|format| format.extension() == ext)
    }

    /// The signature or magic number the format starts with.
    pub fn magic(self) -> &'static [u8] {
        match self {
            Self::Pod5 => POD5_SIGNATURE,
            Self::Blow5 => BLOW5_MAGIC,
            Self::Slow5 => SLOW5_MAGIC,
            Self::Fast5 => HDF5_SIGNATURE,
        }
    }

    /// Conventional file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pod5 => "pod5",
            Self::Blow5 => "blow5",
            Self::Slow5 => "slow5",
            Self::Fast5 => "fast5",
        }
    }

    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pod5 => "POD5",
            Self::Blow5 => "BLOW5",
            Self::Slow5 => "SLOW5",
            Self::Fast5 => "FAST5",
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Error from [`Format::detect_path`].
#[derive(Debug)]
pub enum DetectError {
    /// The file could not be read.
    Io(io::Error),
    /// The leading bytes match no known format.
    Unknown,
}

impl fmt::Display for DetectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(_) => f.write_str("cannot read file"),
            Self::Unknown => f.write_str("not a POD5, SLOW5, BLOW5 or FAST5 file"),
        }
    }
}

impl error::Error for DetectError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Unknown => None,
        }
    }
}

impl From<io::Error> for DetectError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<DetectError> for io::Error {
    fn from(e: DetectError) -> Self {
        match e {
            DetectError::Io(e) => e,
            DetectError::Unknown => io::Error::new(io::ErrorKind::InvalidData, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_each_format_from_its_magic() {
        let cases: [(&[u8], Format); 4] = [
            (b"\x8bPOD\r\n\x1a\n\0\0\0\0\0\0", Format::Pod5),
            (b"BLOW5\x01\x00\x02\x00\x01\x01\0\0\0", Format::Blow5),
            (b"#slow5_version\t0.2.0\n", Format::Slow5),
            (b"\x89HDF\r\n\x1a\n\0\0\0\0\0\0", Format::Fast5),
        ];
        for (prefix, format) in cases {
            assert_eq!(Format::detect(prefix), Some(format));
        }
    }

    #[test]
    fn rejects_unknown_and_short_input() {
        assert_eq!(Format::detect(b"@read1\nACGT\n+\n!!!!\n"), None);
        assert_eq!(Format::detect(b"BLOW5"), None);
        assert_eq!(Format::detect(b""), None);
    }

    #[test]
    fn guesses_from_extension() {
        assert_eq!(Format::from_extension("a/b.BLOW5"), Some(Format::Blow5));
        assert_eq!(Format::from_extension("reads.fast5"), Some(Format::Fast5));
        assert_eq!(Format::from_extension("reads.fastq"), None);
        assert_eq!(Format::from_extension("reads"), None);
    }

    #[test]
    fn detect_len_covers_every_magic() {
        assert!(
            Format::ALL
                .iter()
                .all(|f| f.magic().len() <= Format::DETECT_LEN)
        );
    }
}
