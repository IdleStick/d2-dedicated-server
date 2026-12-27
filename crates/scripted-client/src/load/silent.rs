//! Connections that are opened and then say nothing, opened again whenever the server ends one.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use realm_scripted_client::connect;
use tokio::io::AsyncReadExt;
use tokio::task::JoinSet;
use tokio::time::sleep;

use crate::address_of;

/// Before a connection the server ended is opened again.
const AGAIN: Duration = Duration::from_secs(1);
/// For the connections to stand before the players arrive.
const SETTLE: Duration = Duration::from_secs(2);
const REALM_BLOCK: u8 = 12;
const GAME_BLOCK: u8 = 13;

#[derive(Default)]
struct Port {
    open: AtomicUsize,
    ended: AtomicUsize,
}

pub(crate) struct Held {
    wanted: usize,
    ports: [Arc<Port>; 2],
    open_at_start: [usize; 2],
    tasks: JoinSet<()>,
}

/// With `spread` every connection comes from an address of its own, else all from one per port.
pub(crate) async fn hold(
    realm: &SocketAddr,
    game: &SocketAddr,
    wanted: usize,
    spread: bool,
) -> Held {
    let ports: [Arc<Port>; 2] = Default::default();
    let mut tasks = JoinSet::new();
    for ((&address, block), port) in [(realm, REALM_BLOCK), (game, GAME_BLOCK)]
        .into_iter()
        .zip(&ports)
    {
        for index in 0..wanted {
            let source = address
                .ip()
                .is_loopback()
                .then(|| address_of(block, if spread { index } else { 0 }));
            tasks.spawn(one(source, address, Arc::clone(port)));
        }
    }
    if wanted > 0 {
        sleep(SETTLE).await;
    }
    let open_at_start = ports.each_ref().map(|p| p.open.load(Ordering::Relaxed));
    Held {
        wanted,
        ports,
        open_at_start,
        tasks,
    }
}

async fn one(source: Option<IpAddr>, address: SocketAddr, port: Arc<Port>) {
    loop {
        if let Ok(mut stream) = connect(source, address).await {
            port.open.fetch_add(1, Ordering::Relaxed);
            let mut sink = [0; 64];
            while matches!(stream.read(&mut sink).await, Ok(1..)) {}
            port.open.fetch_sub(1, Ordering::Relaxed);
            port.ended.fetch_add(1, Ordering::Relaxed);
        }
        sleep(AGAIN).await;
    }
}

pub(crate) struct Silent {
    wanted: usize,
    open_at_start: [usize; 2],
    ended: [usize; 2],
}

impl Held {
    pub(crate) fn finish(mut self) -> Option<Silent> {
        self.tasks.abort_all();
        (self.wanted > 0).then(|| Silent {
            wanted: self.wanted,
            open_at_start: self.open_at_start,
            ended: self
                .ports
                .each_ref()
                .map(|p| p.ended.load(Ordering::Relaxed)),
        })
    }
}

impl fmt::Display for Silent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [realm, game] = self.open_at_start;
        let [realm_ended, game_ended] = self.ended;
        write!(
            f,
            "{} each; open after 2 s: realm {realm}, game {game}; ended by the server: realm \
             {realm_ended}, game {game_ended}",
            self.wanted
        )
    }
}
