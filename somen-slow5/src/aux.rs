//! Auxiliary fields: per-read values beyond the eight primary fields.
//!
//! The header declares each auxiliary field's name and type (the last two
//! `#` lines). Values follow the primary fields in every record, in header
//! order. Missing values are `.` in SLOW5 and a sentinel in BLOW5: the
//! type's maximum for integers and enums, NaN for floats, `\0` for char,
//! and length 0 for arrays.

use std::{error, fmt};

/// Scalar element type of an auxiliary field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scalar {
    /// `int8_t`
    I8,
    /// `int16_t`
    I16,
    /// `int32_t`
    I32,
    /// `int64_t`
    I64,
    /// `uint8_t`
    U8,
    /// `uint16_t`
    U16,
    /// `uint32_t`
    U32,
    /// `uint64_t`
    U64,
    /// `float`
    F32,
    /// `double`
    F64,
    /// `char`
    Char,
}

impl Scalar {
    /// The C type name used in headers.
    pub fn name(self) -> &'static str {
        match self {
            Self::I8 => "int8_t",
            Self::I16 => "int16_t",
            Self::I32 => "int32_t",
            Self::I64 => "int64_t",
            Self::U8 => "uint8_t",
            Self::U16 => "uint16_t",
            Self::U32 => "uint32_t",
            Self::U64 => "uint64_t",
            Self::F32 => "float",
            Self::F64 => "double",
            Self::Char => "char",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "int8_t" => Self::I8,
            "int16_t" => Self::I16,
            "int32_t" => Self::I32,
            "int64_t" => Self::I64,
            "uint8_t" => Self::U8,
            "uint16_t" => Self::U16,
            "uint32_t" => Self::U32,
            "uint64_t" => Self::U64,
            "float" => Self::F32,
            "double" => Self::F64,
            "char" => Self::Char,
            _ => return None,
        })
    }

    /// Size of one element in BLOW5, in bytes.
    pub fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 | Self::Char => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::I64 | Self::U64 | Self::F64 => 8,
        }
    }
}

/// Type of an auxiliary field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuxType {
    /// One value.
    Scalar(Scalar),
    /// A 1D array; `char*` is a string.
    Array(Scalar),
    /// An 8-bit enumeration with its labels in value order.
    Enum(Vec<String>),
}

impl AuxType {
    /// Parses a type name from the header's `#` types line.
    pub fn parse(text: &str) -> Result<Self, AuxError> {
        if let Some(labels) = text
            .strip_prefix("enum{")
            .and_then(|rest| rest.strip_suffix('}'))
        {
            return Ok(Self::Enum(labels.split(',').map(str::to_owned).collect()));
        }
        let (name, array) = match text.strip_suffix('*') {
            Some(name) => (name, true),
            None => (text, false),
        };
        let scalar = Scalar::parse(name).ok_or_else(|| AuxError::UnknownType(text.to_owned()))?;
        Ok(if array {
            Self::Array(scalar)
        } else {
            Self::Scalar(scalar)
        })
    }
}

impl fmt::Display for AuxType {
    /// The type name as written in the header's `#` types line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scalar(s) => f.write_str(s.name()),
            Self::Array(s) => write!(f, "{}*", s.name()),
            Self::Enum(labels) => write!(f, "enum{{{}}}", labels.join(",")),
        }
    }
}

/// An auxiliary field declared in the header.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuxField {
    /// Field name.
    pub name: String,
    /// Field type.
    pub ty: AuxType,
}

/// A decoded auxiliary value.
#[derive(Clone, Debug, PartialEq)]
pub enum AuxValue {
    /// Missing (`.` in SLOW5, the sentinel in BLOW5).
    Missing,
    /// Any signed integer scalar.
    Int(i64),
    /// Any unsigned integer scalar.
    UInt(u64),
    /// `float` or `double`.
    Float(f64),
    /// `char`.
    Char(u8),
    /// `char*`.
    String(String),
    /// Enum value; look its label up in the field's [`AuxType::Enum`].
    Enum(u8),
    /// Array of signed integers.
    IntArray(Vec<i64>),
    /// Array of unsigned integers.
    UIntArray(Vec<u64>),
    /// Array of floats.
    FloatArray(Vec<f64>),
}

impl AuxValue {
    /// The value as a signed integer, if it is an integer that fits.
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Int(v) => Some(v),
            Self::UInt(v) => i64::try_from(v).ok(),
            _ => None,
        }
    }

    /// The value as an unsigned integer, if it is a non-negative integer.
    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::UInt(v) => Some(v),
            Self::Int(v) => u64::try_from(v).ok(),
            _ => None,
        }
    }

    /// The value as a float, if it is numeric.
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Float(v) => Some(v),
            Self::Int(v) => Some(v as f64),
            Self::UInt(v) => Some(v as f64),
            _ => None,
        }
    }

    /// The value as a string, if it is one.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }
}

/// Error parsing auxiliary fields.
#[derive(Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum AuxError {
    /// The header names a type this crate does not know.
    UnknownType(String),
    /// A BLOW5 record ends inside an auxiliary field.
    Truncated(String),
    /// A SLOW5 value does not parse as its declared type.
    BadValue {
        /// Field name.
        field: String,
        /// The text that failed to parse.
        text: String,
    },
    /// A record has fewer auxiliary values than the header declares.
    MissingField(String),
    /// A value to write does not fit its field's type: wrong kind, out of
    /// range, equal to the type's missing-value sentinel, or an enum value
    /// without a label.
    WrongType {
        /// Field name.
        field: String,
        /// The value, debug-formatted.
        value: String,
    },
}

impl fmt::Display for AuxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType(t) => write!(f, "unknown auxiliary type {t:?}"),
            Self::Truncated(name) => write!(f, "record ends inside auxiliary field {name}"),
            Self::BadValue { field, text } => {
                write!(f, "invalid value {text:?} for auxiliary field {field}")
            }
            Self::MissingField(name) => write!(f, "record lacks auxiliary field {name}"),
            Self::WrongType { field, value } => {
                write!(f, "value {value} does not fit auxiliary field {field}")
            }
        }
    }
}

impl error::Error for AuxError {}

/// Reads one BLOW5 auxiliary value at the start of `bytes`, returning it and
/// the number of bytes consumed.
pub(crate) fn read_binary(field: &AuxField, bytes: &[u8]) -> Result<(AuxValue, usize), AuxError> {
    let truncated = || AuxError::Truncated(field.name.clone());
    match &field.ty {
        AuxType::Scalar(s) => {
            let raw = bytes.get(..s.size()).ok_or_else(truncated)?;
            Ok((scalar_from_le(*s, raw), s.size()))
        }
        AuxType::Enum(_) => {
            let v = *bytes.first().ok_or_else(truncated)?;
            Ok((
                if v == u8::MAX {
                    AuxValue::Missing
                } else {
                    AuxValue::Enum(v)
                },
                1,
            ))
        }
        AuxType::Array(s) => {
            let len = bytes
                .get(..8)
                .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                .ok_or_else(truncated)?;
            let byte_len = usize::try_from(len)
                .ok()
                .and_then(|n| n.checked_mul(s.size()))
                .ok_or_else(truncated)?;
            let data = bytes.get(8..8 + byte_len).ok_or_else(truncated)?;
            let value = if len == 0 {
                AuxValue::Missing
            } else {
                array_from_le(*s, data)
            };
            Ok((value, 8 + byte_len))
        }
    }
}

/// Appends one value in BLOW5 form, the inverse of [`read_binary`].
/// [`AuxValue::Missing`] becomes the type's sentinel.
pub(crate) fn write_binary(
    field: &AuxField,
    value: &AuxValue,
    out: &mut Vec<u8>,
) -> Result<(), AuxError> {
    let wrong = || AuxError::WrongType {
        field: field.name.clone(),
        value: format!("{value:?}"),
    };
    match &field.ty {
        AuxType::Scalar(s) => write_scalar(*s, value, out).ok_or_else(wrong),
        AuxType::Enum(labels) => {
            let byte = match value {
                AuxValue::Missing => u8::MAX,
                AuxValue::Enum(v) if usize::from(*v) < labels.len() && *v != u8::MAX => *v,
                _ => return Err(wrong()),
            };
            out.push(byte);
            Ok(())
        }
        AuxType::Array(s) => {
            let start = out.len();
            out.extend_from_slice(&[0; 8]);
            let count = match (s, value) {
                (_, AuxValue::Missing) => 0,
                (Scalar::Char, AuxValue::String(text)) => {
                    out.extend_from_slice(text.as_bytes());
                    text.len()
                }
                (Scalar::F32 | Scalar::F64, AuxValue::FloatArray(values)) => {
                    for v in values {
                        write_scalar(*s, &AuxValue::Float(*v), out).ok_or_else(wrong)?;
                    }
                    values.len()
                }
                (_, AuxValue::IntArray(values)) => {
                    for v in values {
                        write_int(*s, i128::from(*v), out).ok_or_else(wrong)?;
                    }
                    values.len()
                }
                (_, AuxValue::UIntArray(values)) => {
                    for v in values {
                        write_int(*s, i128::from(*v), out).ok_or_else(wrong)?;
                    }
                    values.len()
                }
                _ => return Err(wrong()),
            };
            out[start..start + 8].copy_from_slice(&(count as u64).to_le_bytes());
            Ok(())
        }
    }
}

/// Appends a scalar, or returns `None` if the value does not fit.
fn write_scalar(s: Scalar, value: &AuxValue, out: &mut Vec<u8>) -> Option<()> {
    match (s, value) {
        (Scalar::F32, AuxValue::Missing) => out.extend_from_slice(&f32::NAN.to_le_bytes()),
        (Scalar::F64, AuxValue::Missing) => out.extend_from_slice(&f64::NAN.to_le_bytes()),
        (Scalar::F32, v) => out.extend_from_slice(&(v.as_f64()? as f32).to_le_bytes()),
        (Scalar::F64, v) => out.extend_from_slice(&v.as_f64()?.to_le_bytes()),
        (Scalar::Char, AuxValue::Missing) => out.push(0),
        (Scalar::Char, AuxValue::Char(c)) if *c != 0 => out.push(*c),
        (Scalar::Char, _) => return None,
        (_, AuxValue::Missing) => write_sentinel(s, out),
        (_, AuxValue::Int(v)) => write_int(s, i128::from(*v), out)?,
        (_, AuxValue::UInt(v)) => write_int(s, i128::from(*v), out)?,
        _ => return None,
    }
    Some(())
}

fn write_sentinel(s: Scalar, out: &mut Vec<u8>) {
    match s {
        Scalar::I8 => out.extend_from_slice(&i8::MAX.to_le_bytes()),
        Scalar::I16 => out.extend_from_slice(&i16::MAX.to_le_bytes()),
        Scalar::I32 => out.extend_from_slice(&i32::MAX.to_le_bytes()),
        Scalar::I64 => out.extend_from_slice(&i64::MAX.to_le_bytes()),
        Scalar::U8 => out.extend_from_slice(&u8::MAX.to_le_bytes()),
        Scalar::U16 => out.extend_from_slice(&u16::MAX.to_le_bytes()),
        Scalar::U32 => out.extend_from_slice(&u32::MAX.to_le_bytes()),
        Scalar::U64 => out.extend_from_slice(&u64::MAX.to_le_bytes()),
        Scalar::F32 | Scalar::F64 | Scalar::Char => unreachable!("handled by write_scalar"),
    }
}

/// Appends an integer of type `s`. Values out of range, or equal to the
/// type's maximum (the missing-value sentinel), do not fit.
fn write_int(s: Scalar, v: i128, out: &mut Vec<u8>) -> Option<()> {
    macro_rules! int {
        ($t:ty) => {{
            let v = <$t>::try_from(v).ok().filter(|v| *v != <$t>::MAX)?;
            out.extend_from_slice(&v.to_le_bytes());
        }};
    }
    match s {
        Scalar::I8 => int!(i8),
        Scalar::I16 => int!(i16),
        Scalar::I32 => int!(i32),
        Scalar::I64 => int!(i64),
        Scalar::U8 => int!(u8),
        Scalar::U16 => int!(u16),
        Scalar::U32 => int!(u32),
        Scalar::U64 => int!(u64),
        Scalar::F32 | Scalar::F64 | Scalar::Char => return None,
    }
    Some(())
}

fn scalar_from_le(s: Scalar, b: &[u8]) -> AuxValue {
    macro_rules! int {
        ($t:ty, $variant:ident, $wide:ty) => {{
            let v = <$t>::from_le_bytes(b.try_into().unwrap());
            if v == <$t>::MAX {
                AuxValue::Missing
            } else {
                AuxValue::$variant(v as $wide)
            }
        }};
    }
    match s {
        Scalar::I8 => int!(i8, Int, i64),
        Scalar::I16 => int!(i16, Int, i64),
        Scalar::I32 => int!(i32, Int, i64),
        Scalar::I64 => int!(i64, Int, i64),
        Scalar::U8 => int!(u8, UInt, u64),
        Scalar::U16 => int!(u16, UInt, u64),
        Scalar::U32 => int!(u32, UInt, u64),
        Scalar::U64 => int!(u64, UInt, u64),
        Scalar::F32 => float(f64::from(f32::from_le_bytes(b.try_into().unwrap()))),
        Scalar::F64 => float(f64::from_le_bytes(b.try_into().unwrap())),
        Scalar::Char => match b[0] {
            0 => AuxValue::Missing,
            c => AuxValue::Char(c),
        },
    }
}

fn float(v: f64) -> AuxValue {
    if v.is_nan() {
        AuxValue::Missing
    } else {
        AuxValue::Float(v)
    }
}

fn array_from_le(s: Scalar, data: &[u8]) -> AuxValue {
    let chunks = data.chunks_exact(s.size());
    macro_rules! ints {
        ($t:ty, $variant:ident, $wide:ty) => {
            AuxValue::$variant(
                chunks
                    .map(|c| <$t>::from_le_bytes(c.try_into().unwrap()) as $wide)
                    .collect(),
            )
        };
    }
    match s {
        Scalar::Char => {
            // A stored NUL terminator is allowed and counted in the length.
            let text = data.strip_suffix(&[0]).unwrap_or(data);
            AuxValue::String(String::from_utf8_lossy(text).into_owned())
        }
        Scalar::I8 => ints!(i8, IntArray, i64),
        Scalar::I16 => ints!(i16, IntArray, i64),
        Scalar::I32 => ints!(i32, IntArray, i64),
        Scalar::I64 => ints!(i64, IntArray, i64),
        Scalar::U8 => ints!(u8, UIntArray, u64),
        Scalar::U16 => ints!(u16, UIntArray, u64),
        Scalar::U32 => ints!(u32, UIntArray, u64),
        Scalar::U64 => ints!(u64, UIntArray, u64),
        Scalar::F32 => AuxValue::FloatArray(
            chunks
                .map(|c| f64::from(f32::from_le_bytes(c.try_into().unwrap())))
                .collect(),
        ),
        Scalar::F64 => ints!(f64, FloatArray, f64),
    }
}

/// Parses one SLOW5 text value.
pub(crate) fn parse_text(field: &AuxField, text: &str) -> Result<AuxValue, AuxError> {
    if text == "." {
        return Ok(AuxValue::Missing);
    }
    let bad = || AuxError::BadValue {
        field: field.name.clone(),
        text: text.to_owned(),
    };
    match &field.ty {
        AuxType::Enum(_) => text.parse().map(AuxValue::Enum).map_err(|_| bad()),
        AuxType::Scalar(Scalar::Char) => {
            let mut bytes = text.bytes();
            match (bytes.next(), bytes.next()) {
                (Some(c), None) => Ok(AuxValue::Char(c)),
                _ => Err(bad()),
            }
        }
        AuxType::Scalar(s) => parse_scalar(*s, text).ok_or_else(bad),
        AuxType::Array(Scalar::Char) => Ok(AuxValue::String(text.to_owned())),
        AuxType::Array(s) => {
            let values: Option<Vec<AuxValue>> =
                text.split(',').map(|item| parse_scalar(*s, item)).collect();
            let values = values.ok_or_else(bad)?;
            Ok(match s {
                Scalar::F32 | Scalar::F64 => {
                    AuxValue::FloatArray(values.iter().filter_map(AuxValue::as_f64).collect())
                }
                Scalar::U8 | Scalar::U16 | Scalar::U32 | Scalar::U64 => {
                    AuxValue::UIntArray(values.iter().filter_map(AuxValue::as_u64).collect())
                }
                _ => AuxValue::IntArray(values.iter().filter_map(AuxValue::as_i64).collect()),
            })
        }
    }
}

fn parse_scalar(s: Scalar, text: &str) -> Option<AuxValue> {
    Some(match s {
        Scalar::I8 => AuxValue::Int(text.parse::<i8>().ok()?.into()),
        Scalar::I16 => AuxValue::Int(text.parse::<i16>().ok()?.into()),
        Scalar::I32 => AuxValue::Int(text.parse::<i32>().ok()?.into()),
        Scalar::I64 => AuxValue::Int(text.parse().ok()?),
        Scalar::U8 => AuxValue::UInt(text.parse::<u8>().ok()?.into()),
        Scalar::U16 => AuxValue::UInt(text.parse::<u16>().ok()?.into()),
        Scalar::U32 => AuxValue::UInt(text.parse::<u32>().ok()?.into()),
        Scalar::U64 => AuxValue::UInt(text.parse().ok()?),
        Scalar::F32 | Scalar::F64 => AuxValue::Float(text.parse().ok()?),
        Scalar::Char => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(ty: &str) -> AuxField {
        AuxField {
            name: "f".into(),
            ty: AuxType::parse(ty).unwrap(),
        }
    }

    #[test]
    fn parses_type_names() {
        assert_eq!(
            AuxType::parse("char*").unwrap(),
            AuxType::Array(Scalar::Char)
        );
        assert_eq!(
            AuxType::parse("uint8_t").unwrap(),
            AuxType::Scalar(Scalar::U8)
        );
        assert_eq!(
            AuxType::parse("enum{a,b}").unwrap(),
            AuxType::Enum(vec!["a".into(), "b".into()])
        );
        assert!(AuxType::parse("bool").is_err());
    }

    #[test]
    fn reads_binary_values_and_sentinels() {
        assert_eq!(
            read_binary(&field("int32_t"), &(-5i32).to_le_bytes()).unwrap(),
            (AuxValue::Int(-5), 4)
        );
        assert_eq!(
            read_binary(&field("uint8_t"), &[255]).unwrap(),
            (AuxValue::Missing, 1)
        );
        assert_eq!(
            read_binary(&field("float"), &f32::NAN.to_le_bytes()).unwrap(),
            (AuxValue::Missing, 4)
        );
        let mut s = 3u64.to_le_bytes().to_vec();
        s.extend(b"504");
        assert_eq!(
            read_binary(&field("char*"), &s).unwrap(),
            (AuxValue::String("504".into()), 11)
        );
        assert_eq!(
            read_binary(&field("char*"), &0u64.to_le_bytes()).unwrap(),
            (AuxValue::Missing, 8)
        );
        assert!(read_binary(&field("uint64_t"), &[1, 2]).is_err());
    }

    #[test]
    fn parses_text_values() {
        assert_eq!(
            parse_text(&field("double"), "1.5").unwrap(),
            AuxValue::Float(1.5)
        );
        assert_eq!(
            parse_text(&field("uint8_t"), ".").unwrap(),
            AuxValue::Missing
        );
        assert_eq!(
            parse_text(&field("int16_t*"), "1,-2").unwrap(),
            AuxValue::IntArray(vec![1, -2])
        );
        assert!(parse_text(&field("uint8_t"), "300").is_err());
    }
}
