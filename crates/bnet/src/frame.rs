//! Framing: the first-byte protocol selector, BNCS frames and MCP frames.
//!
//! The decoders are incremental: hand them the bytes received so far. `Ok(None)` means more are
//! needed; otherwise drop `Frame::consumed` bytes from the front of the buffer. A frame that
//! declares more than the limit is refused from its header alone, so a caller's buffer never has
//! to grow past the limit.

/// Largest BNCS frame, header included. Comfortably above the longest message the client builds.
pub const BNCS_MAX_FRAME: usize = 8192;
/// Largest MCP frame. The client reads realm packets into a 0x400 byte buffer
/// (`McpConnect::ReadAndParsePacket`), so the realm must not send longer ones.
pub const MCP_MAX_FRAME: usize = 1024;

const BNCS_MARKER: u8 = 0xff;
pub(crate) const BNCS_HEADER: usize = 4;
pub(crate) const MCP_HEADER: usize = 3;

/// The single byte a connection opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selector {
    /// BNCS, and also the realm (MCP) connection.
    Game = 0x01,
    /// BNFTP file transfer.
    FileTransfer = 0x02,
}

impl TryFrom<u8> for Selector {
    type Error = FrameError;

    fn try_from(byte: u8) -> Result<Self, FrameError> {
        match byte {
            0x01 => Ok(Self::Game),
            0x02 => Ok(Self::FileTransfer),
            other => Err(FrameError::UnknownSelector(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("unknown protocol selector {0:#04x}")]
    UnknownSelector(u8),
    #[error("frame does not start with 0xff")]
    BadMarker,
    #[error("declared frame length {0} is shorter than the header")]
    BadLength(usize),
    #[error("declared frame length {0} exceeds the limit")]
    TooLarge(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    pub id: u8,
    pub body: &'a [u8],
    /// Bytes this frame occupies at the front of the buffer.
    pub consumed: usize,
}

/// `FF id len16 body`, the length counting the header.
pub fn bncs(buf: &[u8]) -> Result<Option<Frame<'_>>, FrameError> {
    if buf.first().is_some_and(|&b| b != BNCS_MARKER) {
        return Err(FrameError::BadMarker);
    }
    let Some(&[_, id, lo, hi]) = buf.first_chunk() else {
        return Ok(None);
    };
    body(buf, id, [lo, hi], BNCS_HEADER, BNCS_MAX_FRAME)
}

/// `len16 id body`, the length counting the header.
pub fn mcp(buf: &[u8]) -> Result<Option<Frame<'_>>, FrameError> {
    let Some(&[lo, hi, id]) = buf.first_chunk() else {
        return Ok(None);
    };
    body(buf, id, [lo, hi], MCP_HEADER, MCP_MAX_FRAME)
}

fn body(
    buf: &[u8],
    id: u8,
    len: [u8; 2],
    header: usize,
    limit: usize,
) -> Result<Option<Frame<'_>>, FrameError> {
    let len = usize::from(u16::from_le_bytes(len));
    if len < header {
        return Err(FrameError::BadLength(len));
    }
    if len > limit {
        return Err(FrameError::TooLarge(len));
    }
    Ok(buf.get(header..len).map(|body| Frame {
        id,
        body,
        consumed: len,
    }))
}
