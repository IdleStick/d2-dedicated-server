//! BNFTP version 1, the file transfer that follows selector 0x02. Layouts as
//! `BnDownload::BnetDownloadFileII` builds the request and reads the reply.

use crate::frame::FrameError;
use crate::wire::{Reader, Writer};
use crate::{DecodeError, EncodeError};

pub const VERSION_1: u16 = 0x0100;
/// Everything before the file name of a request.
const REQUEST_FIXED: usize = 32;
/// Fixed part, the client's 260 byte name buffer.
const MAX_REQUEST: usize = REQUEST_FIXED + 260;
/// The client halts on a reply header of 0x100 bytes or more.
const MAX_REPLY_HEADER: usize = 0xff;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub version: u16,
    pub platform: u32,
    pub product: u32,
    pub banner_id: u32,
    pub banner_extension: u32,
    /// Resume offset.
    pub start_position: u32,
    /// `FILETIME` of the client's cached copy.
    pub file_time: u64,
    pub file_name: String,
}

impl Request {
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::default();
        w.u16(0);
        w.u16(self.version);
        w.u32(self.platform);
        w.u32(self.product);
        w.u32(self.banner_id);
        w.u32(self.banner_extension);
        w.u32(self.start_position);
        w.u64(self.file_time);
        w.text(&self.file_name);
        let mut out = w.finish(MAX_REQUEST)?;
        let length = u16::try_from(out.len()).map_err(|_| EncodeError::TooLarge)?;
        out[..2].copy_from_slice(&length.to_le_bytes());
        Ok(out)
    }

    /// Incremental, like the decoders in [`crate::frame`]: `Ok(None)` asks for more bytes,
    /// otherwise the request and the bytes it used.
    pub fn decode(buf: &[u8]) -> Result<Option<(Self, usize)>, RequestError> {
        let Some(&length) = buf.first_chunk() else {
            return Ok(None);
        };
        let length = usize::from(u16::from_le_bytes(length));
        if length <= REQUEST_FIXED {
            return Err(FrameError::BadLength(length).into());
        }
        if length > MAX_REQUEST {
            return Err(FrameError::TooLarge(length).into());
        }
        let Some(body) = buf.get(2..length) else {
            return Ok(None);
        };
        let mut r = Reader::new(body);
        let request = Self {
            version: r.u16()?,
            platform: r.u32()?,
            product: r.u32()?,
            banner_id: r.u32()?,
            banner_extension: r.u32()?,
            start_position: r.u32()?,
            file_time: r.u64()?,
            file_name: r.text()?,
        };
        Ok(Some((request, length)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Decode(#[from] DecodeError),
}

/// The header before the file bytes, which run from the requested start position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyHeader {
    pub file_size: u32,
    pub banner_id: u32,
    pub banner_extension: u32,
    pub file_time: u64,
    pub file_name: String,
}

impl ReplyHeader {
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::default();
        w.u32(0);
        w.u32(self.file_size);
        w.u32(self.banner_id);
        w.u32(self.banner_extension);
        w.u64(self.file_time);
        w.text(&self.file_name);
        let mut out = w.finish(MAX_REPLY_HEADER)?;
        let length = u32::try_from(out.len()).map_err(|_| EncodeError::TooLarge)?;
        out[..4].copy_from_slice(&length.to_le_bytes());
        Ok(out)
    }

    /// `Ok(None)` asks for more bytes, otherwise the header and its length.
    pub fn decode(buf: &[u8]) -> Result<Option<(Self, usize)>, RequestError> {
        let Some(&length) = buf.first_chunk() else {
            return Ok(None);
        };
        let length = usize::try_from(u32::from_le_bytes(length)).unwrap_or(usize::MAX);
        if length < 4 {
            return Err(FrameError::BadLength(length).into());
        }
        if length > MAX_REPLY_HEADER {
            return Err(FrameError::TooLarge(length).into());
        }
        let Some(body) = buf.get(4..length) else {
            return Ok(None);
        };
        let mut r = Reader::new(body);
        let header = Self {
            file_size: r.u32()?,
            banner_id: r.u32()?,
            banner_extension: r.u32()?,
            file_time: r.u64()?,
            file_name: r.text()?,
        };
        Ok(Some((header, length)))
    }
}
