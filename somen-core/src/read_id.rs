//! Read identifiers.

use std::{
    error::Error as StdError,
    fmt::{self, Display, Formatter},
    str::FromStr,
};

/// A read id: the 16 bytes of a UUID.
///
/// POD5 stores read ids as UUIDs. FAST5 and SLOW5 store them as strings,
/// which in ONT data are hyphenated UUIDs; parse them with [`str::parse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReadId(pub [u8; 16]);

impl Display for ReadId {
    /// Formats as a lowercase hyphenated UUID.
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (i, byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// An error returned when a string is not a hyphenated or plain hex UUID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseReadIdError(String);

impl Display for ParseReadIdError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "invalid read id: {:?}", self.0)
    }
}

impl StdError for ParseReadIdError {}

impl FromStr for ReadId {
    type Err = ParseReadIdError;

    /// Parses `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` or 32 hex digits.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || ParseReadIdError(text.to_owned());
        let trimmed = text.trim();
        let hex: Vec<u8> = match trimmed.len() {
            36 => {
                let bytes = trimmed.as_bytes();
                if [8, 13, 18, 23].iter().any(|&i| bytes[i] != b'-') {
                    return Err(error());
                }
                bytes.iter().copied().filter(|&b| b != b'-').collect()
            }
            32 => trimmed.as_bytes().to_vec(),
            _ => return Err(error()),
        };
        if hex.len() != 32 {
            return Err(error());
        }
        let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        let mut out = [0u8; 16];
        for (i, pair) in hex.as_chunks::<2>().0.iter().enumerate() {
            out[i] = (digit(pair[0]).ok_or_else(error)? << 4) | digit(pair[1]).ok_or_else(error)?;
        }
        Ok(Self(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_hyphenated_and_plain() {
        let text = "0000a1b2-c3d4-e5f6-0718-293a4b5c6d7e";
        let id: ReadId = text.parse().unwrap();
        assert_eq!(id.to_string(), text);
        assert_eq!(text.replace('-', "").parse::<ReadId>().unwrap(), id);
        assert!("not-a-uuid".parse::<ReadId>().is_err());
        assert!(
            "0000a1b2xc3d4-e5f6-0718-293a4b5c6d7e"
                .parse::<ReadId>()
                .is_err()
        );
        assert!(
            "zz00a1b2-c3d4-e5f6-0718-293a4b5c6d7e"
                .parse::<ReadId>()
                .is_err()
        );
    }
}
