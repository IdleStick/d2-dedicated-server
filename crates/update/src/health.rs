//! Asking the running server for its version. The helper and the window need no HTTP client for
//! one request to this computer.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use semver::Version;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_ANSWER_BYTES: u64 = 4096;

#[derive(Deserialize)]
struct Liveness {
    service: String,
    version: Version,
}

/// The version `/healthz` on `address` (`[health] bind`) reports. `None`: nothing of ours answers.
pub fn running_version(address: SocketAddr) -> Option<Version> {
    // "All addresses" cannot be connected to everywhere; this computer can.
    let mut address = address;
    if address.ip().is_unspecified() {
        address.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    parse(&ask(address).ok()?)
}

fn ask(address: SocketAddr) -> io::Result<Vec<u8>> {
    let mut stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    write!(
        stream,
        "GET /healthz HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )?;
    let mut answer = Vec::new();
    stream.take(MAX_ANSWER_BYTES).read_to_end(&mut answer)?;
    Ok(answer)
}

fn parse(answer: &[u8]) -> Option<Version> {
    let answer = std::str::from_utf8(answer).ok()?;
    let (head, body) = answer.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 200 ") {
        return None;
    }
    let liveness: Liveness = serde_json::from_str(body).ok()?;
    (liveness.service == "sanctuary").then_some(liveness.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_liveness_answer_counts() {
        let answer = |service| {
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n\
                 {{\"service\":\"{service}\",\"version\":\"1.2.3\",\"status\":\"alive\"}}"
            )
        };
        assert_eq!(
            parse(answer("sanctuary").as_bytes()),
            Some(Version::new(1, 2, 3))
        );
        assert_eq!(parse(answer("other").as_bytes()), None);
        assert_eq!(parse(b"HTTP/1.1 404 Not Found\r\n\r\n"), None);
    }
}
