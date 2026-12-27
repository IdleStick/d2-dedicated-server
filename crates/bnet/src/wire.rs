//! Little-endian field reader and writer shared by the codecs.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("message ends inside a field")]
    Truncated,
    #[error("invalid value in field {0}")]
    Invalid(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    #[error("string holds a NUL or a character above U+00FF")]
    UnencodableText,
    #[error("message exceeds the frame limit")]
    TooLarge,
    #[error("invalid value in field {0}")]
    Invalid(&'static str),
}

/// A value that must not reach logs: password hashes, proofs, tickets and join tokens.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Secret<T>(pub T);

impl<T> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Declares the codes of one reply field. Codes the realm never needs to name survive a round
/// trip as `Other`.
macro_rules! codes {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $code:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
            Other(u32),
        }

        impl $name {
            pub fn code(self) -> u32 {
                match self {
                    $(Self::$variant => $code,)+
                    Self::Other(code) => code,
                }
            }
        }

        impl From<u32> for $name {
            fn from(code: u32) -> Self {
                match code {
                    $($code => Self::$variant,)+
                    other => Self::Other(other),
                }
            }
        }
    };
}
pub(crate) use codes;

/// Reads fields from one message body. Bytes after the last field are ignored.
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(body: &'a [u8]) -> Self {
        Self { rest: body }
    }

    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], DecodeError> {
        let (head, tail) = self
            .rest
            .split_at_checked(count)
            .ok_or(DecodeError::Truncated)?;
        self.rest = tail;
        Ok(head)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(u8::from_le_bytes(self.array()?))
    }

    pub(crate) fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub(crate) fn words<const N: usize>(&mut self) -> Result<[u32; N], DecodeError> {
        let mut out = [0; N];
        for word in &mut out {
            *word = self.u32()?;
        }
        Ok(out)
    }

    /// A NUL-terminated byte string, without the NUL.
    pub(crate) fn bytes_z(&mut self) -> Result<Vec<u8>, DecodeError> {
        let end = self
            .rest
            .iter()
            .position(|&b| b == 0)
            .ok_or(DecodeError::Truncated)?;
        let text = self.take(end)?.to_vec();
        self.take(1)?;
        Ok(text)
    }

    pub(crate) fn text(&mut self) -> Result<String, DecodeError> {
        Ok(latin1(&self.bytes_z()?))
    }

    pub(crate) fn texts(&mut self, count: usize) -> Result<Vec<String>, DecodeError> {
        (0..count).map(|_| self.text()).collect()
    }

    pub(crate) fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.rest)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }
}

pub(crate) fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Builds one message. The first failure is remembered and reported by `finish`, so that
/// encoders read as a plain list of fields.
#[derive(Default)]
pub(crate) struct Writer {
    out: Vec<u8>,
    error: Option<EncodeError>,
}

impl Writer {
    pub(crate) fn with_header(header: &[u8]) -> Self {
        Self {
            out: header.to_vec(),
            error: None,
        }
    }

    pub(crate) fn fail(&mut self, error: EncodeError) {
        self.error.get_or_insert(error);
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.raw(&value.to_le_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.raw(&value.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.raw(&value.to_le_bytes());
    }

    pub(crate) fn words(&mut self, values: &[u32]) {
        for &value in values {
            self.u32(value);
        }
    }

    /// A count field that must hold the length of a list.
    pub(crate) fn count<T: TryFrom<usize> + Default>(&mut self, len: usize) -> T {
        T::try_from(len).unwrap_or_else(|_| {
            self.fail(EncodeError::TooLarge);
            T::default()
        })
    }

    pub(crate) fn bytes_z(&mut self, bytes: &[u8]) {
        if bytes.contains(&0) {
            self.fail(EncodeError::UnencodableText);
        }
        self.raw(bytes);
        self.u8(0);
    }

    pub(crate) fn text(&mut self, text: &str) {
        for c in text.chars() {
            match u8::try_from(c) {
                Ok(b) if b != 0 => self.u8(b),
                _ => self.fail(EncodeError::UnencodableText),
            }
        }
        self.u8(0);
    }

    pub(crate) fn texts(&mut self, texts: &[String]) {
        for text in texts {
            self.text(text);
        }
    }

    /// The finished bytes, refused when longer than `limit`.
    pub(crate) fn finish(self, limit: usize) -> Result<Vec<u8>, EncodeError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if self.out.len() > limit {
            return Err(EncodeError::TooLarge);
        }
        Ok(self.out)
    }
}
