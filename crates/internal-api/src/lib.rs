//! Messages between Sanctuary's own roles, and the HTTP clients that carry them.
//!
//! Every request carries the internal token as a bearer token. The addresses are private: they
//! must never be reachable from the Internet.
//!
//! A server answers 2xx with the reply, or [`REFUSED_STATUS`] with a [`Refusal`]. Anything else is a
//! fault and reaches the caller as [`ApiError::Unavailable`].

mod client;
mod messages;
mod shutdown;

pub use client::{ApiError, ControlClient, WorkerClient, report_connections};
pub use messages::*;
pub use shutdown::*;

/// Whether an `Authorization` header carries the internal token. The time taken does not depend on
/// where the two differ.
pub fn bearer_matches(authorization: &[u8], token: &str) -> bool {
    let Some(given) = authorization.strip_prefix(b"Bearer ") else {
        return false;
    };
    let token = token.as_bytes();
    given.len() == token.len()
        && std::hint::black_box(
            given
                .iter()
                .zip(token)
                .fold(0, |difference, (a, b)| difference | (a ^ b)),
        ) == 0
}

/// The request was understood and refused for the [`Refusal`] in the body.
pub const REFUSED_STATUS: u16 = 409;

/// Paths of the control role. `{}` segments are written in axum's syntax.
pub mod control_paths {
    /// GET: `Vec<GameSummary>`. POST [`CreateGame`](crate::CreateGame): `GameSummary`.
    pub const GAMES: &str = "/internal/games";
    /// POST [`GameQuery`](crate::GameQuery): `GameDetails`.
    pub const GAME_DETAILS: &str = "/internal/games/details";
    /// POST [`JoinGame`](crate::JoinGame): `JoinGranted`.
    pub const JOIN: &str = "/internal/games/join";
    /// POST [`SetPlayers`](crate::SetPlayers): `()`.
    pub const PLAYERS: &str = "/internal/games/players";
    /// POST [`RedeemTicket`](crate::RedeemTicket): `RedeemedTicket`.
    pub const REDEEM_TICKET: &str = "/internal/tickets/redeem";
    /// POST [`WorkerReport`](crate::WorkerReport): `WorkerReportAccepted`.
    pub const WORKER_REPORT: &str = "/internal/workers/report";
    /// POST [`CommitSave`](crate::CommitSave): `SaveCommitted`.
    pub const COMMIT_SAVE: &str = "/internal/characters/save";
    /// POST [`ReleaseCharacter`](crate::ReleaseCharacter): `()`.
    pub const RELEASE_CHARACTER: &str = "/internal/characters/release";
    /// POST [`SyncConnections`](crate::SyncConnections): `SyncReply`.
    pub const SYNC: &str = "/internal/sync";
}

/// Paths of a worker.
pub mod worker_paths {
    /// POST [`HostGame`](crate::HostGame): `()`.
    pub const HOST_GAME: &str = "/internal/games";
    /// POST [`AdmitCharacter`](crate::AdmitCharacter): `Route`.
    pub const ADMIT: &str = "/internal/games/admit";
    /// POST [`SetGamePlayers`](crate::SetGamePlayers): `()`.
    pub const PLAYERS: &str = "/internal/games/players";
}
