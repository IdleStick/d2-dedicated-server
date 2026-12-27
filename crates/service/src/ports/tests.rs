use std::path::PathBuf;

use realm_config::RealmConfig;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use super::*;

fn context() -> AppContext {
    AppContext::new(
        Arc::new(RealmConfig::default()),
        CancellationToken::new(),
        PathBuf::new(),
        None,
        "token",
    )
}

/// Holds a free loopback port and starts a role's wait for it.
async fn taken(
    context: &AppContext,
) -> (
    std::net::TcpListener,
    SocketAddr,
    tokio::task::JoinHandle<Option<TcpListener>>,
) {
    let holder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = holder.local_addr().unwrap();
    let role = context.clone();
    let wait = tokio::spawn(async move { bind_public(&role, PublicPort::Game, address).await });
    while !context.closed_ports().contains(PublicPort::Game) {
        tokio::task::yield_now().await;
    }
    assert!(!context.closed_ports().contains(PublicPort::Realm));
    (holder, address, wait)
}

#[tokio::test]
async fn a_taken_port_is_bound_once_it_is_freed() {
    let context = context();
    let (holder, address, wait) = taken(&context).await;
    drop(holder);
    let listener = wait.await.unwrap().unwrap();
    assert!(!context.closed_ports().contains(PublicPort::Game));
    let (client, accepted) = tokio::join!(TcpStream::connect(address), listener.accept());
    client.unwrap();
    accepted.unwrap();
}

#[tokio::test]
async fn a_wait_ends_with_the_program_and_leaves_nothing_behind() {
    let context = context();
    let (_holder, _, wait) = taken(&context).await;
    context.shutdown.cancel();
    assert!(wait.await.unwrap().is_none());
    assert!(!context.closed_ports().contains(PublicPort::Game));
}
