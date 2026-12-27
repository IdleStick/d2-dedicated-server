//! One connection's two directions: buffered frames in, a bounded queue out.

use realm_bnet::bncs;
use realm_bnet::frame::{Frame, FrameError};
use realm_bnet::mcp;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Duration, timeout};
use tokio_util::sync::CancellationToken;

/// Above the longest burst the realm sends at once: a full game list or channel.
const QUEUED_FRAMES: usize = 256;
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const READ_CHUNK: usize = 1024;

pub(crate) type Parser = for<'a> fn(&'a [u8]) -> Result<Option<Frame<'a>>, FrameError>;

pub(crate) struct Inbox {
    half: OwnedReadHalf,
    buffer: Vec<u8>,
}

impl Inbox {
    pub(crate) fn new(half: OwnedReadHalf) -> Self {
        Self {
            half,
            buffer: Vec::new(),
        }
    }

    /// Waits for more bytes; false when the peer is gone. Safe to cancel.
    ///
    /// The buffer stays below one frame plus one read, because the parsers refuse an oversized
    /// frame from its header.
    pub(crate) async fn fill(&mut self) -> bool {
        let mut chunk = [0; READ_CHUNK];
        match self.half.read(&mut chunk).await {
            Ok(0) | Err(_) => false,
            Ok(read) => {
                self.buffer.extend_from_slice(&chunk[..read]);
                true
            }
        }
    }

    pub(crate) fn buffered(&self) -> &[u8] {
        &self.buffer
    }

    pub(crate) fn skip(&mut self, count: usize) {
        self.buffer.drain(..count.min(self.buffer.len()));
    }

    /// The next whole frame's id and body.
    pub(crate) fn frame(&mut self, parse: Parser) -> Result<Option<(u8, Vec<u8>)>, FrameError> {
        let Some(frame) = parse(&self.buffer)? else {
            return Ok(None);
        };
        let (id, body, consumed) = (frame.id, frame.body.to_vec(), frame.consumed);
        self.skip(consumed);
        Ok(Some((id, body)))
    }
}

/// Where a connection's messages are put. A client that does not read them is disconnected.
#[derive(Clone)]
pub(crate) struct Outbox {
    queue: mpsc::Sender<Vec<u8>>,
    /// Cancelled to end the connection.
    pub(crate) kill: CancellationToken,
}

impl Outbox {
    /// The queue and the task that writes it out; the task ends once every `Outbox` is gone.
    pub(crate) fn start(
        mut half: OwnedWriteHalf,
        kill: CancellationToken,
    ) -> (Self, JoinHandle<()>) {
        let (queue, mut frames) = mpsc::channel::<Vec<u8>>(QUEUED_FRAMES);
        let stop = kill.clone();
        let writer = tokio::spawn(async move {
            let write = async {
                while let Some(frame) = frames.recv().await {
                    if !matches!(
                        timeout(WRITE_TIMEOUT, half.write_all(&frame)).await,
                        Ok(Ok(()))
                    ) {
                        break;
                    }
                }
            };
            tokio::select! {
                () = write => {}
                () = stop.cancelled() => {}
            }
            stop.cancel();
        });
        (Self { queue, kill }, writer)
    }

    pub(crate) fn send(&self, frame: Vec<u8>) {
        // A closed queue means the connection is already ending.
        if let Err(mpsc::error::TrySendError::Full(_)) = self.queue.try_send(frame) {
            tracing::info!("a client does not read: disconnecting it");
            self.kill.cancel();
        }
    }

    pub(crate) fn bncs(&self, message: &bncs::ServerMessage) {
        match message.encode() {
            Ok(frame) => self.send(frame),
            Err(error) => tracing::error!(%error, id = message.id(), "cannot encode a BNCS reply"),
        }
    }

    pub(crate) fn mcp(&self, message: &mcp::ServerMessage) {
        match message.encode() {
            Ok(frame) => self.send(frame),
            Err(error) => tracing::error!(%error, id = message.id(), "cannot encode an MCP reply"),
        }
    }
}
