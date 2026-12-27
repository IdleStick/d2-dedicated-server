//! Sans-IO codecs for the wire protocols a Diablo II 1.14d client speaks to a realm.
//!
//! Every message can be encoded and decoded, so the same types serve the realm and a scripted
//! client. Strings are byte transparent: each wire byte is one `char` in `U+0000..=U+00FF`, so
//! whatever a client sends is relayed unchanged and decoding cannot fail on a foreign code page.
//! Binary "strings" (character statstrings) are `Vec<u8>`.

pub mod auth;
pub mod bncs;
pub mod bnftp;
pub mod d2gs;
pub mod frame;
pub mod mcp;
pub mod statstring;
mod wire;

pub use wire::{DecodeError, EncodeError, Secret};
