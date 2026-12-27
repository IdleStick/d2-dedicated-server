//! A framed TCP connection to the realm.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use realm_bnet::frame::{self, Frame, FrameError};
use realm_bnet::mcp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio::time::timeout;

use crate::ScriptError;

/// How long any one answer may take; generous, so that only a hang fails.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// Connects, from `source` when the player is to come from an address of its own.
pub async fn connect(
    source: Option<IpAddr>,
    address: SocketAddr,
) -> Result<TcpStream, ScriptError> {
    let socket = if address.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    if let Some(source) = source {
        socket.bind(SocketAddr::new(source, 0))?;
    }
    let stream = timeout(PATIENCE, socket.connect(address))
        .await
        .map_err(|_| ScriptError::Timeout("accept the connection"))??;
    stream.set_nodelay(true)?;
    Ok(stream)
}

pub struct Wire {
    pub stream: TcpStream,
    buffer: Vec<u8>,
}

impl Wire {
    pub async fn open(address: SocketAddr, opening: &[u8]) -> Result<Self, ScriptError> {
        Self::open_from(None, address, opening).await
    }

    pub async fn open_from(
        source: Option<IpAddr>,
        address: SocketAddr,
        opening: &[u8],
    ) -> Result<Self, ScriptError> {
        let mut wire = Self {
            stream: connect(source, address).await?,
            buffer: Vec::new(),
        };
        wire.write(opening).await?;
        Ok(wire)
    }

    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), ScriptError> {
        Ok(self.stream.write_all(bytes).await?)
    }

    /// The next frame. Safe to cancel: what has arrived stays buffered.
    pub(crate) async fn frame(
        &mut self,
        parse: for<'a> fn(&'a [u8]) -> Result<Option<Frame<'a>>, FrameError>,
    ) -> Result<(u8, Vec<u8>), ScriptError> {
        loop {
            if let Some(frame) = parse(&self.buffer)? {
                let (id, body, used) = (frame.id, frame.body.to_vec(), frame.consumed);
                self.buffer.drain(..used);
                return Ok((id, body));
            }
            let mut chunk = [0; 4096];
            let read = self.stream.read(&mut chunk).await?;
            if read == 0 {
                return Err(ScriptError::Closed);
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }

    /// Reads until the server closes the connection.
    pub async fn closed(&mut self) -> Result<(), ScriptError> {
        let mut rest = Vec::new();
        // A reset is as good an end as an orderly close.
        let _ = timeout(PATIENCE, self.stream.read_to_end(&mut rest))
            .await
            .map_err(|_| ScriptError::Timeout("close the connection"))?;
        Ok(())
    }

    pub async fn mcp(
        &mut self,
        message: mcp::ClientMessage,
    ) -> Result<mcp::ServerMessage, ScriptError> {
        self.write(&message.encode()?).await?;
        self.mcp_reply().await
    }

    pub async fn mcp_reply(&mut self) -> Result<mcp::ServerMessage, ScriptError> {
        let (id, body) = timeout(PATIENCE, self.frame(frame::mcp))
            .await
            .map_err(|_| ScriptError::Timeout("answer on the realm connection"))??;
        Ok(mcp::ServerMessage::decode(id, &body)?)
    }
}
