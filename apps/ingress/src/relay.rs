//! One client connection: greeting, join, ticket, engine, then bytes both ways.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use realm_bnet::d2gs::{Greeting, JOIN_LEN, Join};
use realm_internal_api::{Connected, RedeemTicket, Route};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::TcpStream;
use tokio::time::{error::Elapsed, timeout};

use crate::limits::{Gate, Limits, Refused};
use crate::redeem::{Redeem, RedeemError};
use crate::sessions::Sessions;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Refusal {
    #[error("client connection failed: {0}")]
    Client(io::Error),
    #[error("no complete join before the deadline")]
    Deadline,
    #[error("closed during the join")]
    Truncated,
    #[error("not a join packet")]
    NotAJoin,
    #[error(transparent)]
    Limit(#[from] Refused),
    #[error("the ticket is unknown, used, expired or for another character")]
    TicketRefused,
    #[error("{0}: {cause}", cause = .0.0)]
    Redeem(RedeemError),
    #[error("engine connection failed: {0}")]
    Engine(io::Error),
    #[error("engine did not answer in time")]
    EngineTimeout,
    #[error("engine sent an unexpected greeting")]
    EngineGreeting,
}

impl Refusal {
    /// Whether this counts against the address: our own faults must not lock a player out.
    fn is_client_fault(&self) -> bool {
        matches!(
            self,
            Self::Client(_)
                | Self::Deadline
                | Self::Truncated
                | Self::NotAJoin
                | Self::TicketRefused
        )
    }

    fn is_our_fault(&self) -> bool {
        matches!(
            self,
            Self::Redeem(_) | Self::Engine(_) | Self::EngineTimeout | Self::EngineGreeting
        )
    }
}

pub(crate) async fn handle<R: Redeem>(
    mut client: TcpStream,
    ip: IpAddr,
    tickets: &R,
    sessions: &Arc<Sessions>,
    gate: &Gate,
    limits: Limits,
) {
    let (mut engine, connected) = match open_route(&mut client, ip, tickets, gate, limits).await {
        Ok(Some(route)) => route,
        Ok(None) => {
            tracing::debug!(peer = %ip, "closed without joining");
            return;
        }
        Err(refusal) => {
            if refusal.is_client_fault() {
                gate.record_failure(ip);
            }
            if refusal.is_our_fault() {
                tracing::warn!(peer = %ip, reason = %refusal, "join refused");
            } else {
                tracing::info!(peer = %ip, reason = %refusal, "join refused");
            }
            return;
        }
    };
    let session = sessions.add(connected);
    tokio::select! {
        // Both sockets close with this function: the engine saves a lost connection.
        () = session.closed.cancelled() => tracing::info!(peer = %ip, "disconnected by the realm"),
        relayed = copy_bidirectional(&mut client, &mut engine) => match relayed {
            Ok((up, down)) => tracing::debug!(peer = %ip, up, down, "relay closed"),
            // Players and engines drop connections without closing them; this is not a fault.
            Err(error) => tracing::debug!(peer = %ip, %error, "relay ended"),
        },
    }
}

/// The engine connection this client may use and whose it is; `None` for the client's address
/// probe.
async fn open_route<R: Redeem>(
    client: &mut TcpStream,
    ip: IpAddr,
    tickets: &R,
    gate: &Gate,
    limits: Limits,
) -> Result<Option<(TcpStream, Connected)>, Refusal> {
    client.set_nodelay(true).map_err(Refusal::Client)?;
    let Some(mut join) = timeout(limits.join_deadline, read_join(client))
        .await
        .map_err(|_: Elapsed| Refusal::Deadline)??
    else {
        return Ok(None);
    };

    gate.check_failures(ip)?;
    let character = join.name();
    let ticket = RedeemTicket {
        token: join.game_token(),
        hash: join.game_hash(),
        character_name: character.to_string(),
        class: join.class(),
        address: ip,
    };
    let redeemed = tickets
        .redeem(ticket)
        .await
        .map_err(Refusal::Redeem)?
        .ok_or(Refusal::TicketRefused)?;
    let route = redeemed.route;

    join.set_game_token(route.engine_token);
    join.set_game_hash(route.engine_hash);
    join.set_product(ENGINE_PRODUCT);
    let engine = timeout(
        limits.engine_deadline,
        enter_engine(&route, join.as_bytes()),
    )
    .await
    .map_err(|_: Elapsed| Refusal::EngineTimeout)??;
    tracing::info!(peer = %ip, ?character, engine = %route.engine_address, "joined");
    let connected = Connected {
        account_id: redeemed.account_id,
        character_id: Some(redeemed.character_id),
        address: ip,
    };
    Ok(Some((engine, connected)))
}

/// The only product constant `d2-server` lets into a realm game (`JOIN_PRODUCT_CONSTANT` in its
/// `session.rs`), for both editions. No 1.14d client sends it; the edition was checked when the
/// ticket was issued.
pub(crate) const ENGINE_PRODUCT: u32 = 0xed5f_cc50;

/// The client must be told that what follows is Huffman framed, and so must the engine say.
const GREETING: Greeting = Greeting::Compressed;

/// Greets the client and reads its join. Closing before sending anything is what the client
/// does when its user enters the address, so that is not a failure.
async fn read_join(client: &mut TcpStream) -> Result<Option<Join>, Refusal> {
    // A probe may already be gone; the read below tells that apart from a failed join.
    if let Err(error) = client.write_all(&GREETING.encode()).await {
        tracing::debug!(%error, "greeting not delivered");
        return Ok(None);
    }
    let mut bytes = [0; JOIN_LEN];
    let mut filled = 0;
    while filled < JOIN_LEN {
        match client.read(&mut bytes[filled..]).await {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(Refusal::Truncated),
            Ok(read) => filled += read,
            Err(error) if filled == 0 => {
                tracing::debug!(%error, "closed before joining");
                return Ok(None);
            }
            Err(error) => return Err(Refusal::Client(error)),
        }
    }
    Join::decode(&bytes)
        .map(Some)
        .map_err(|_| Refusal::NotAJoin)
}

async fn enter_engine(route: &Route, join: &[u8; JOIN_LEN]) -> Result<TcpStream, Refusal> {
    let mut engine = TcpStream::connect(SocketAddr::from(route.engine_address))
        .await
        .map_err(Refusal::Engine)?;
    engine.set_nodelay(true).map_err(Refusal::Engine)?;
    // The client has had its greeting already, so the engine's stops here.
    let mut greeting = GREETING.encode();
    engine
        .read_exact(&mut greeting)
        .await
        .map_err(Refusal::Engine)?;
    if greeting != GREETING.encode() {
        return Err(Refusal::EngineGreeting);
    }
    engine.write_all(join).await.map_err(Refusal::Engine)?;
    Ok(engine)
}
