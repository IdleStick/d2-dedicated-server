//! A player without a screen: the retail client's side of the realm and game protocols, for the
//! realm's tests and for load runs. It is never shipped.

mod bncs;
pub mod game;
mod huffman;
mod packets;
mod wire;

use std::io;

use realm_bnet::frame::FrameError;
use realm_bnet::{DecodeError, EncodeError};

pub use bncs::{CLIENT_TOKEN, Client};
pub use wire::{PATIENCE, Wire, connect};

#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("connection failed: {0}")]
    Io(#[from] io::Error),
    #[error("the server closed the connection")]
    Closed,
    #[error("the server did not {0} in time")]
    Timeout(&'static str),
    #[error("bad frame: {0}")]
    Frame(#[from] FrameError),
    #[error("bad message: {0}")]
    Decode(#[from] DecodeError),
    #[error("cannot encode: {0}")]
    Encode(#[from] EncodeError),
    #[error("the game stream cannot be split into packets")]
    Desync,
    /// The `Debug` form of messages redacts their secrets.
    #[error("unexpected answer: {0}")]
    Unexpected(String),
    #[error("the version check was refused with {0:#x}")]
    VersionRefused(u32),
}
