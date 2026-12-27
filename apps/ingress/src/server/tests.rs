//! A fake client and a fake engine over loopback sockets.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Mutex;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

use super::*;
use crate::redeem::RedeemError;
use crate::relay::ENGINE_PRODUCT;
use crate::sessions::Sessions;
use realm_bnet::d2gs::JOIN_LEN;
use realm_domain::{AccountId, CharacterId};
use realm_internal_api::{Connected, RedeemTicket, RedeemedTicket, Route};
use uuid::Uuid;

/// Spelled out, so that the test does not merely agree with the codec.
const GREETING: [u8; 2] = [0xAF, 0x01];

/// Only a hang reaches this; the assertions themselves do not wait.
const PATIENCE: Duration = Duration::from_secs(10);
const CLASS: u8 = 4;
const ENGINE_TOKEN: u16 = 0x0102;
const ENGINE_HASH: u32 = 0x0304_0506;

type Ticket = (u16, u32);

/// Tickets by token and hash, each good for one character.
#[derive(Default)]
struct Memory(Mutex<HashMap<Ticket, (&'static str, u8, SocketAddrV4)>>);

impl Redeem for Memory {
    async fn redeem(&self, claim: RedeemTicket) -> Result<Option<RedeemedTicket>, RedeemError> {
        let entry = self.0.lock().unwrap().remove(&(claim.token, claim.hash));
        Ok(entry
            .filter(|(name, class, _)| {
                name.eq_ignore_ascii_case(&claim.character_name) && *class == claim.class
            })
            .map(|(_, _, engine_address)| RedeemedTicket {
                route: Route {
                    engine_address,
                    engine_token: ENGINE_TOKEN,
                    engine_hash: ENGINE_HASH,
                },
                account_id: AccountId::from(Uuid::from_u128(1)),
                character_id: CharacterId::from(Uuid::from_u128(2)),
            }))
    }
}

struct Rig {
    address: SocketAddr,
    engine: TcpListener,
    tickets: Arc<Memory>,
    sessions: Arc<Sessions>,
    shutdown: CancellationToken,
    server: JoinHandle<()>,
}

async fn loopback() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    (listener, address)
}

async fn rig(limits: Limits) -> Rig {
    let (listener, address) = loopback().await;
    let (engine, _) = loopback().await;
    let tickets = Arc::new(Memory::default());
    let sessions = Arc::<Sessions>::default();
    let shutdown = CancellationToken::new();
    let server = tokio::spawn(serve(
        listener,
        Arc::clone(&tickets),
        Arc::clone(&sessions),
        limits,
        shutdown.clone(),
    ));
    Rig {
        address,
        engine,
        tickets,
        sessions,
        shutdown,
        server,
    }
}

impl Rig {
    fn issue(&self) -> Ticket {
        let ticket = (0xAABB, 0x1122_3344);
        let SocketAddr::V4(engine) = self.engine.local_addr().unwrap() else {
            panic!("the engine listens on IPv4");
        };
        self.tickets
            .0
            .lock()
            .unwrap()
            .insert(ticket, ("Tester", CLASS, engine));
        ticket
    }

    /// A client that has been greeted.
    async fn client(&self) -> TcpStream {
        let mut client = TcpStream::connect(self.address).await.unwrap();
        assert_eq!(read::<2>(&mut client).await, GREETING);
        client
    }

    async fn accept_engine(&self) -> TcpStream {
        let (mut engine, _) = timeout(PATIENCE, self.engine.accept())
            .await
            .unwrap()
            .unwrap();
        engine.write_all(&GREETING).await.unwrap();
        engine
    }
}

fn join((token, hash): Ticket, name: &str, class: u8) -> [u8; JOIN_LEN] {
    let mut packet = [0; JOIN_LEN];
    packet[0] = 0x68;
    packet[1..5].copy_from_slice(&hash.to_le_bytes());
    packet[5..7].copy_from_slice(&token.to_le_bytes());
    packet[7] = class;
    packet[8] = 0x0E;
    packet[21..21 + name.len()].copy_from_slice(name.as_bytes());
    // The client leaves old memory after the terminator.
    packet[21 + name.len() + 1..].fill(0xCC);
    packet
}

async fn read<const N: usize>(stream: &mut TcpStream) -> [u8; N] {
    let mut bytes = [0; N];
    timeout(PATIENCE, stream.read_exact(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    bytes
}

async fn read_to_end(stream: &mut TcpStream) -> Vec<u8> {
    let mut bytes = Vec::new();
    timeout(PATIENCE, stream.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    bytes
}

async fn assert_refused(rig: &Rig, packet: [u8; JOIN_LEN]) {
    let mut client = rig.client().await;
    client.write_all(&packet).await.unwrap();
    assert!(read_to_end(&mut client).await.is_empty());
}

async fn assert_engine_untouched(rig: &Rig) {
    let accepted = timeout(Duration::from_millis(100), rig.engine.accept()).await;
    assert!(accepted.is_err(), "ingress reached the engine");
}

#[tokio::test]
async fn a_valid_join_is_rewritten_and_relayed_both_ways() {
    let rig = rig(Limits::default()).await;
    let ticket = rig.issue();
    let mut client = rig.client().await;
    let sent = join(ticket, "TESTER", CLASS);
    // Bytes sent right behind the join must not be lost.
    let mut burst = sent.to_vec();
    burst.extend_from_slice(b"early");
    client.write_all(&burst).await.unwrap();

    let mut engine = rig.accept_engine().await;
    let mut expected = sent;
    expected[1..5].copy_from_slice(&ENGINE_HASH.to_le_bytes());
    expected[5..7].copy_from_slice(&ENGINE_TOKEN.to_le_bytes());
    expected[12..16].copy_from_slice(&ENGINE_PRODUCT.to_le_bytes());
    // The garbage behind the name, which the engine would compare.
    expected[21 + "TESTER".len()..].fill(0);
    assert_eq!(read::<JOIN_LEN>(&mut engine).await, expected);
    assert_eq!(&read::<5>(&mut engine).await, b"early");

    // More than any buffer on the way, in both directions at once.
    let up: Vec<u8> = (0..1_000_000_u32).map(|i| (i % 251) as u8).collect();
    let down: Vec<u8> = up.iter().rev().copied().collect();
    let (mut client_read, mut client_write) = client.into_split();
    let (mut engine_read, mut engine_write) = engine.into_split();
    let (mut got_up, mut got_down) = (Vec::new(), Vec::new());
    let transfer = async {
        tokio::join!(
            async {
                client_write.write_all(&up).await.unwrap();
                client_write.shutdown().await.unwrap();
            },
            async {
                engine_read.read_to_end(&mut got_up).await.unwrap();
                // The client has half-closed; the engine can still be heard.
                engine_write.write_all(&down).await.unwrap();
                engine_write.shutdown().await.unwrap();
            },
            async { client_read.read_to_end(&mut got_down).await.unwrap() },
        )
    };
    timeout(PATIENCE, transfer).await.unwrap();
    assert!(got_up == up);
    assert!(got_down == down);
}

#[tokio::test]
async fn a_ticket_works_once() {
    let rig = rig(Limits::default()).await;
    let packet = join(rig.issue(), "Tester", CLASS);
    let mut client = rig.client().await;
    client.write_all(&packet).await.unwrap();
    let mut engine = rig.accept_engine().await;
    read::<JOIN_LEN>(&mut engine).await;

    assert_refused(&rig, packet).await;
    assert_engine_untouched(&rig).await;
}

#[tokio::test]
async fn a_join_that_does_not_match_its_ticket_is_refused() {
    let rig = rig(Limits::default()).await;
    let other = (1, 1);
    rig.issue();
    assert_refused(&rig, join(other, "Tester", CLASS)).await;
    assert_refused(&rig, join(rig.issue(), "Someone", CLASS)).await;
    assert_refused(&rig, join(rig.issue(), "Teste", CLASS)).await;
    assert_refused(&rig, join(rig.issue(), "Tester", CLASS + 1)).await;
    let mut unterminated = join(rig.issue(), "Tester", CLASS);
    unterminated[21..].fill(b'T');
    assert_refused(&rig, unterminated).await;
    let mut not_a_join = join(rig.issue(), "Tester", CLASS);
    not_a_join[0] = 0x69;
    assert_refused(&rig, not_a_join).await;
    assert_engine_untouched(&rig).await;
}

#[tokio::test]
async fn an_engine_with_another_greeting_is_refused() {
    let rig = rig(Limits::default()).await;
    let mut client = rig.client().await;
    client
        .write_all(&join(rig.issue(), "Tester", CLASS))
        .await
        .unwrap();
    let (mut engine, _) = rig.engine.accept().await.unwrap();
    engine.write_all(&[0xAF, 0x00]).await.unwrap();
    assert!(read_to_end(&mut client).await.is_empty());
    assert!(read_to_end(&mut engine).await.is_empty());
}

#[tokio::test]
async fn a_slow_client_is_cut_off() {
    let rig = rig(Limits {
        join_deadline: Duration::from_millis(200),
        ..Limits::default()
    })
    .await;
    let packet = join(rig.issue(), "Tester", CLASS);
    let mut client = rig.client().await;
    client.write_all(&packet[..10]).await.unwrap();
    assert!(read_to_end(&mut client).await.is_empty());
    assert_engine_untouched(&rig).await;
}

#[tokio::test]
async fn probes_are_not_failures_but_bad_joins_are() {
    let rig = rig(Limits {
        failed_joins_per_ip: 1,
        ..Limits::default()
    })
    .await;
    for _ in 0..3 {
        drop(rig.client().await);
    }
    assert_refused(&rig, join((1, 1), "Tester", CLASS)).await;
    // Blocked now: closed without even a greeting.
    let mut client = TcpStream::connect(rig.address).await.unwrap();
    assert!(read_to_end(&mut client).await.is_empty());
}

#[tokio::test]
async fn connections_per_address_are_limited() {
    let rig = rig(Limits {
        connections_per_ip: 2,
        ..Limits::default()
    })
    .await;
    let _first = rig.client().await;
    let _second = rig.client().await;
    let mut third = TcpStream::connect(rig.address).await.unwrap();
    assert!(read_to_end(&mut third).await.is_empty());
}

#[tokio::test]
async fn shutdown_closes_relays_after_the_grace() {
    let rig = rig(Limits {
        shutdown_grace: Duration::from_millis(100),
        ..Limits::default()
    })
    .await;
    let mut client = rig.client().await;
    client
        .write_all(&join(rig.issue(), "Tester", CLASS))
        .await
        .unwrap();
    let mut engine = rig.accept_engine().await;
    read::<JOIN_LEN>(&mut engine).await;

    rig.shutdown.cancel();
    timeout(PATIENCE, rig.server).await.unwrap().unwrap();
    assert!(read_to_end(&mut client).await.is_empty());
    assert!(TcpStream::connect(rig.address).await.is_err());
}

#[tokio::test]
async fn a_disconnect_from_control_ends_the_relay_of_that_character_only() {
    let rig = rig(Limits::default()).await;
    let mut client = rig.client().await;
    client
        .write_all(&join(rig.issue(), "Tester", CLASS))
        .await
        .unwrap();
    let mut engine = rig.accept_engine().await;
    read::<JOIN_LEN>(&mut engine).await;
    client.write_all(b"x").await.unwrap();
    read::<1>(&mut engine).await;

    let this = Connected {
        account_id: AccountId::from(Uuid::from_u128(1)),
        character_id: Some(CharacterId::from(Uuid::from_u128(2))),
        address: Ipv4Addr::LOCALHOST.into(),
    };
    let other = Connected {
        character_id: None,
        ..this
    };
    rig.sessions.disconnect(&[other]);
    client.write_all(b"y").await.unwrap();
    assert_eq!(&read::<1>(&mut engine).await, b"y");

    rig.sessions.disconnect(&[this]);
    assert!(read_to_end(&mut client).await.is_empty());
    assert!(read_to_end(&mut engine).await.is_empty());
}
