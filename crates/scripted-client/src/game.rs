//! The game connection, as the client uses it in a realm game: join, say that the act is loaded,
//! walk, ping and leave (`D2Client/Game/Msg.cpp`, `D2Net/Src/Client.cpp`).

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};

use realm_bnet::d2gs::{Greeting, JOIN_ID, JOIN_LEN, JOIN_PRODUCT_EXPANSION};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::{PATIENCE, ScriptError, connect, huffman, packets};

const WALK: u8 = 0x01;
const LEAVE: u8 = 0x69;
const ENTER: u8 = 0x6b;
const PING: u8 = 0x6d;
const CLIENT_VERSION: u32 = 0x0e;
/// The second constant of the join request.
const JOIN_CONSTANT: u32 = 0x91a5_19b6;
const ENGLISH: u8 = 0;
/// The name field of the join request.
const NAME_LENGTH: usize = 16;
/// Blocks from this first byte on carry their length in two bytes.
const LONG_BLOCK: u8 = 0xf0;
/// No block of the engine decodes to more.
const BLOCK_LIMIT: usize = 16 * 1024;

/// What the realm's answer to a join gives the client to enter with.
#[derive(Clone, Copy)]
pub struct Admission<'a> {
    pub token: u16,
    pub hash: u32,
    pub class: u8,
    pub character: &'a str,
}

pub struct Game {
    stream: TcpStream,
    input: Vec<u8>,
    packets: VecDeque<Vec<u8>>,
}

impl Game {
    /// Connects, reads the greeting and asks to join.
    pub async fn join(
        source: Option<IpAddr>,
        address: SocketAddr,
        admission: Admission<'_>,
    ) -> Result<Self, ScriptError> {
        let mut stream = connect(source, address).await?;
        let mut greeting = [0; 2];
        timeout(PATIENCE, stream.read_exact(&mut greeting))
            .await
            .map_err(|_| ScriptError::Timeout("greet on the game connection"))??;
        if Greeting::decode(greeting)? != Greeting::Compressed {
            return Err(ScriptError::Desync);
        }
        let mut game = Self {
            stream,
            input: Vec::new(),
            packets: VecDeque::new(),
        };
        let mut join = Vec::with_capacity(JOIN_LEN);
        join.push(JOIN_ID);
        join.extend_from_slice(&admission.hash.to_le_bytes());
        join.extend_from_slice(&admission.token.to_le_bytes());
        join.push(admission.class);
        join.extend_from_slice(&CLIENT_VERSION.to_le_bytes());
        join.extend_from_slice(&JOIN_PRODUCT_EXPANSION.to_le_bytes());
        join.extend_from_slice(&JOIN_CONSTANT.to_le_bytes());
        join.push(ENGLISH);
        let mut name = [0; NAME_LENGTH];
        for (to, from) in name.iter_mut().zip(admission.character.bytes()) {
            *to = from;
        }
        join.extend_from_slice(&name);
        game.send(&join).await?;
        Ok(game)
    }

    async fn send(&mut self, packet: &[u8]) -> Result<(), ScriptError> {
        Ok(self.stream.write_all(packet).await?)
    }

    /// The server has loaded the character; this puts it into the act.
    pub async fn enter(&mut self) -> Result<(), ScriptError> {
        self.send(&[ENTER]).await
    }

    pub async fn walk(&mut self, x: u16, y: u16) -> Result<(), ScriptError> {
        let mut packet = [WALK, 0, 0, 0, 0];
        packet[1..3].copy_from_slice(&x.to_le_bytes());
        packet[3..].copy_from_slice(&y.to_le_bytes());
        self.send(&packet).await
    }

    /// `tick` is in milliseconds; `delay` is half the average round trip.
    pub async fn ping(&mut self, tick: u32, delay: u32) -> Result<(), ScriptError> {
        let mut packet = [0; 13];
        packet[0] = PING;
        packet[1..5].copy_from_slice(&tick.to_le_bytes());
        packet[5..9].copy_from_slice(&delay.to_le_bytes());
        self.send(&packet).await
    }

    pub async fn leave(&mut self) -> Result<(), ScriptError> {
        self.send(&[LEAVE]).await
    }

    /// The next packet of the server. Safe to cancel: what has arrived stays buffered.
    pub async fn packet(&mut self) -> Result<Vec<u8>, ScriptError> {
        loop {
            if let Some(packet) = self.packets.pop_front() {
                return Ok(packet);
            }
            if self.unpack()? {
                continue;
            }
            let mut chunk = [0; 4096];
            let read = self.stream.read(&mut chunk).await?;
            if read == 0 {
                return Err(ScriptError::Closed);
            }
            self.input.extend_from_slice(&chunk[..read]);
        }
    }

    /// Splits the first block of the input into packets, if it is all there.
    fn unpack(&mut self) -> Result<bool, ScriptError> {
        let (head, length) = match *self.input {
            [first, ..] if first < LONG_BLOCK => (1, usize::from(first)),
            [first, second, ..] => (
                2,
                usize::from(first - LONG_BLOCK) << 8 | usize::from(second),
            ),
            _ => return Ok(false),
        };
        if length < head {
            return Err(ScriptError::Desync);
        }
        if self.input.len() < length {
            return Ok(false);
        }
        let block = huffman::decompress(&self.input[head..length], BLOCK_LIMIT)
            .ok_or(ScriptError::Desync)?;
        self.input.drain(..length);
        let mut rest = block.as_slice();
        while !rest.is_empty() {
            let size = packets::size(rest).ok_or(ScriptError::Desync)?;
            self.packets.push_back(rest[..size].to_vec());
            rest = &rest[size..];
        }
        Ok(true)
    }
}
