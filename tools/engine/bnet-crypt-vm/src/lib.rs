//! The names that d2-server takes from `bnet-crypt-vm`, written from d2-server's own use of them
//! (`crates/d2-server-game/src/realm_proof.rs`), with no verifier behind them.
//!
//! d2-server uses the crate only for an optional Diablo II Resurrected login proof, which
//! Sanctuary never turns on. [`Vm::embedded`] returns `None`, so turning it on fails at startup
//! and no login can ever be accepted.

#![forbid(unsafe_code)]

use std::{num::NonZeroUsize, time::Duration};

/// The entitlement bit d2-server documents for the Reign of the Warlock DLC.
pub const ROTW_DLC: u32 = 4;

/// Has no values: no verifier exists in this build.
pub enum Vm {}

impl Vm {
    pub fn embedded() -> Option<Self> {
        None
    }

    pub fn set_login_limit(&mut self, _limit: NonZeroUsize) {
        match *self {}
    }

    pub fn challenge(&self, _exporter: [u8; 32], _ttl: Duration) -> Option<PendingLogin> {
        match *self {}
    }
}

/// Has no values, because only a [`Vm`] could start a login.
pub enum PendingLogin {}

impl PendingLogin {
    pub fn nonce(&self) -> [u8; 32] {
        match *self {}
    }

    pub fn authorize(
        &mut self,
        _proof: &[u8],
        _token: &[u8],
        _machine_hash: &[u8],
    ) -> Result<Login, u32> {
        match *self {}
    }
}

pub struct Login {
    pub entitlements: u32,
    pub user_hash: [u8; 32],
}
