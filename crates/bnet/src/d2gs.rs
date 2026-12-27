//! The part of the game server protocol a proxy touches: the greeting and the join request.

use std::fmt;

use crate::DecodeError;
use crate::wire::latin1;

/// The unframed greeting a game server sends on accept (`D2Net/Src/Server.cpp`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Greeting {
    /// Server packets follow as sent.
    Raw,
    /// Server packets are compressed and length prefixed.
    Compressed,
}

const GREETING_ID: u8 = 0xaf;

impl Greeting {
    pub fn encode(self) -> [u8; 2] {
        [GREETING_ID, u8::from(self == Self::Compressed)]
    }

    pub fn decode(bytes: [u8; 2]) -> Result<Self, DecodeError> {
        match bytes {
            [GREETING_ID, 0] => Ok(Self::Raw),
            [GREETING_ID, 1] => Ok(Self::Compressed),
            _ => Err(DecodeError::Invalid("greeting")),
        }
    }
}

pub const JOIN_ID: u8 = 0x68;
pub const JOIN_LEN: usize = 37;
/// Product constants of the join request, from a capture of the retail client.
pub const JOIN_PRODUCT_EXPANSION: u32 = 0xed5d_cc50;
pub const JOIN_PRODUCT_CLASSIC: u32 = 0x2185_edd6;

const HASH: usize = 1;
const TOKEN: usize = 5;
const CLASS: usize = 7;
const VERSION: usize = 8;
const PRODUCT: usize = 12;
const LOCALE: usize = 20;
const NAME: usize = 21;

/// The client's `0x68` join request, forwarded after rewriting the route fields. The retail client
/// leaves garbage after the name's NUL; it is zeroed, because the engine compares the whole field.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Join([u8; JOIN_LEN]);

impl Join {
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let mut packet: [u8; JOIN_LEN] = bytes.try_into().map_err(|_| DecodeError::Truncated)?;
        if packet[0] != JOIN_ID {
            return Err(DecodeError::Invalid("packet id"));
        }
        packet[NAME..]
            .iter_mut()
            .skip_while(|byte| **byte != 0)
            .for_each(|byte| *byte = 0);
        Ok(Self(packet))
    }

    pub fn as_bytes(&self) -> &[u8; JOIN_LEN] {
        &self.0
    }

    pub fn game_hash(&self) -> u32 {
        u32::from_le_bytes(self.field(HASH))
    }

    pub fn set_game_hash(&mut self, hash: u32) {
        self.0[HASH..HASH + 4].copy_from_slice(&hash.to_le_bytes());
    }

    pub fn game_token(&self) -> u16 {
        u16::from_le_bytes(self.field(TOKEN))
    }

    pub fn set_game_token(&mut self, token: u16) {
        self.0[TOKEN..TOKEN + 2].copy_from_slice(&token.to_le_bytes());
    }

    pub fn class(&self) -> u8 {
        self.0[CLASS]
    }

    pub fn version(&self) -> u32 {
        u32::from_le_bytes(self.field(VERSION))
    }

    pub fn product(&self) -> u32 {
        u32::from_le_bytes(self.field(PRODUCT))
    }

    pub fn set_product(&mut self, product: u32) {
        self.0[PRODUCT..PRODUCT + 4].copy_from_slice(&product.to_le_bytes());
    }

    pub fn locale(&self) -> u8 {
        self.0[LOCALE]
    }

    /// The character name, up to the first NUL.
    pub fn name(&self) -> String {
        let field = &self.0[NAME..];
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        latin1(&field[..end])
    }

    fn field<const N: usize>(&self, at: usize) -> [u8; N] {
        let mut out = [0; N];
        out.copy_from_slice(&self.0[at..at + N]);
        out
    }
}

/// Leaves out the game hash and token.
impl fmt::Debug for Join {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Join")
            .field("name", &self.name())
            .field("class", &self.class())
            .field("version", &self.version())
            .field("product", &self.product())
            .finish_non_exhaustive()
    }
}
