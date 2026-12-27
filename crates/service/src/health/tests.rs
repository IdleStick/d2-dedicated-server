use std::net::SocketAddr;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::*;
use crate::{AppContext, bind_public};

const PASSWORD: &str = "hunter2";

/// Serves on a free loopback port until the test's runtime ends.
async fn serve(postgres: Option<PgStore>) -> SocketAddr {
    serve_with(postgres, ClosedPorts::default()).await
}

async fn serve_with(postgres: Option<PgStore>, closed_ports: ClosedPorts) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(serve_health(
        listener,
        postgres,
        closed_ports,
        CancellationToken::new(),
    ));
    address
}

/// Returns the status, the JSON body and the whole raw response.
async fn get_json(address: SocketAddr, path: &str) -> (u16, Value, String) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let status = response.split(' ').nth(1).unwrap().parse().unwrap();
    let body = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
    (status, body, response)
}

#[tokio::test]
async fn without_a_database_the_program_is_ready() {
    let address = serve(None).await;
    let (status, body, _) = get_json(address, "/healthz").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"service": "sanctuary", "version": env!("CARGO_PKG_VERSION"), "status": "alive"})
    );
    let (status, body, _) = get_json(address, "/readyz").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"service": "sanctuary", "status": "ready", "dependencies": []})
    );
}

#[tokio::test]
async fn an_unreachable_database_gives_503_without_details() {
    // A port that was just free, so that connecting to it is refused.
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let url = format!("postgres://realm:{PASSWORD}@127.0.0.1:{port}/realm");
    let address = serve(Some(PgStore::connect_lazy(&url, 1).unwrap())).await;

    let (status, body, response) = get_json(address, "/readyz").await;
    assert_eq!(status, 503);
    assert_eq!(
        body,
        json!({"service": "sanctuary", "status": "not_ready", "dependencies": [
            {"name": "postgres", "status": "down"},
        ]})
    );
    assert!(!response.contains(PASSWORD));
    assert!(!response.contains(&port.to_string()));
    assert_eq!(get_json(address, "/healthz").await.0, 200);
}

#[tokio::test]
#[ignore = "requires PostgreSQL, see docs/DEVELOPMENT.md"]
async fn a_live_database_is_ready() {
    let url = std::env::var("DATABASE_URL").unwrap();
    let address = serve(Some(PgStore::connect_lazy(&url, 1).unwrap())).await;

    let (status, body, _) = get_json(address, "/readyz").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "ready");
}

#[tokio::test]
async fn a_public_port_that_is_not_open_means_not_ready() {
    let context = AppContext::new(
        std::sync::Arc::default(),
        CancellationToken::new(),
        std::path::PathBuf::new(),
        None,
        "token",
    );
    let holder = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken = holder.local_addr().unwrap();
    let role = context.clone();
    tokio::spawn(async move { bind_public(&role, PublicPort::Realm, taken).await });
    while !context.closed_ports().contains(PublicPort::Realm) {
        tokio::task::yield_now().await;
    }
    let address = serve_with(None, context.closed_ports().clone()).await;
    let (status, body, _) = get_json(address, "/readyz").await;
    assert_eq!(status, 503);
    assert_eq!(
        body["dependencies"],
        json!([{"name": "realm_port", "status": "down"}])
    );
}
