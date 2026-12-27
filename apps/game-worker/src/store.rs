//! The store the engine believes it talks to: the few RESP2 commands it sends, answered from the
//! worker's own state. It is not a Redis, and everything else is an error.

use std::io;
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::shard::{CharacterKey, SaveAnswer, SaveRequest, Shard};
use crate::wire;

/// An engine holds one connection; the rest is room for one that it dropped.
const MAX_CONNECTIONS: usize = 8;
/// The exit path pushes the events of every game in one command.
const MAX_ARGS: usize = 4096;
/// Larger than any save (under 16 KiB) and than the longest script.
const MAX_ARG: usize = 64 * 1024;
const MAX_COMMAND: usize = 1024 * 1024;
const MAX_LINE: usize = 32;

/// SHA-256 of the two save scripts of d2-server at commit 42cb37c. The tests cannot carry those
/// scripts, so they use stand-ins.
#[cfg(not(test))]
const SAVE_SCRIPT: &str = "f9068731009cd0de421ff44081958fb491239636448f6d0efe4183771a276627";
#[cfg(not(test))]
const SALE_SCRIPT: &str = "7a3c62a3d32b51915e152e1ced6d9f21d6df9f54761072495d538e4009af7ca7";
#[cfg(test)]
const SAVE_SCRIPT: &str = "30357b2a47da5580b764458aa0e1e90b051241f3e4cd4f43df2b773f4c887c5b";
#[cfg(test)]
const SALE_SCRIPT: &str = "58b45095a996c11bffa614007850058c4175bb0dfbe8cfdc11651d2746bc177f";
const SAVE_KEYS: usize = 4;
const SALE_KEYS: usize = 5;
/// What one Stone of Jordan weighs in the engine.
const SALE_WEIGHT: &[u8] = b"1";

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Ok,
    Int(usize),
    Bulk(Option<Vec<u8>>),
    Array(Vec<Option<Vec<u8>>>),
    Error(&'static str),
}

pub(crate) async fn serve(
    listener: TcpListener,
    shard: Arc<Shard>,
    stop: CancellationToken,
    connections: TaskTracker,
) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let accepted = tokio::select! {
            () = stop.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let stream = match accepted {
            Ok((stream, _)) => stream,
            Err(error) => {
                tracing::warn!(%error, "cannot accept an engine connection");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
        };
        let Ok(slot) = slots.clone().try_acquire_owned() else {
            tracing::warn!("too many engine store connections");
            continue;
        };
        let shard = shard.clone();
        let stop = stop.clone();
        connections.spawn(async move {
            if let Err(error) = converse(stream, &shard, &stop).await {
                tracing::warn!(gsid = %shard.gsid, %error, "engine store connection failed");
            }
            drop(slot);
        });
    }
}

async fn converse(stream: TcpStream, shard: &Shard, stop: &CancellationToken) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut stream = BufReader::new(stream);
    loop {
        // Only waiting is interrupted: a command that was read is carried out.
        let command = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            command = read_command(&mut stream) => command?,
        };
        let Some(command) = command else {
            return Ok(());
        };
        let answer = execute(shard, command).await;
        stream.get_mut().write_all(&encode(&answer)).await?;
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "not a command of the engine")
}

async fn read_length(
    stream: &mut (impl AsyncBufReadExt + Unpin),
    prefix: u8,
    limit: usize,
) -> io::Result<Option<usize>> {
    let mut line = Vec::new();
    (&mut *stream)
        .take(MAX_LINE as u64)
        .read_until(b'\n', &mut line)
        .await?;
    if line.is_empty() {
        return Ok(None);
    }
    line.strip_suffix(b"\r\n")
        .and_then(|line| line.strip_prefix(&[prefix]))
        .and_then(number::<usize>)
        .filter(|&length| length <= limit)
        .map(Some)
        .ok_or_else(invalid)
}

/// `None` when the connection ended between two commands.
async fn read_command(
    stream: &mut (impl AsyncBufReadExt + AsyncRead + Unpin),
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(count) = read_length(stream, b'*', MAX_ARGS).await? else {
        return Ok(None);
    };
    let mut args = Vec::new();
    let mut total = 0;
    for _ in 0..count {
        let length = read_length(stream, b'$', MAX_ARG)
            .await?
            .ok_or_else(invalid)?;
        total += length;
        if total > MAX_COMMAND {
            return Err(invalid());
        }
        let mut arg = vec![0; length + 2];
        stream.read_exact(&mut arg).await?;
        if !arg.ends_with(b"\r\n") {
            return Err(invalid());
        }
        arg.truncate(length);
        args.push(arg);
    }
    Ok(Some(args))
}

fn encode(answer: &Answer) -> Vec<u8> {
    fn bulk(out: &mut Vec<u8>, value: Option<&[u8]>) {
        match value {
            None => out.extend_from_slice(b"$-1\r\n"),
            Some(value) => {
                out.extend_from_slice(format!("${}\r\n", value.len()).as_bytes());
                out.extend_from_slice(value);
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    let mut out = Vec::new();
    match answer {
        Answer::Ok => out.extend_from_slice(b"+OK\r\n"),
        Answer::Int(value) => out.extend_from_slice(format!(":{value}\r\n").as_bytes()),
        Answer::Bulk(value) => bulk(&mut out, value.as_deref()),
        Answer::Array(values) => {
            out.extend_from_slice(format!("*{}\r\n", values.len()).as_bytes());
            for value in values {
                bulk(&mut out, value.as_deref());
            }
        }
        Answer::Error(text) => out.extend_from_slice(format!("-ERR {text}\r\n").as_bytes()),
    }
    out
}

async fn execute(shard: &Shard, command: Vec<Vec<u8>>) -> Answer {
    let args: Vec<&[u8]> = command.iter().map(Vec::as_slice).collect();
    let server = format!("{:x}", shard.gsid.get()).into_bytes();
    let own = |key: &[u8], prefix: &[u8]| key.strip_prefix(prefix) == Some(&server[..]);
    match args.as_slice() {
        [b"SET", key, _, b"PX", _] if own(key, b"realmd:gs:") => {
            shard.heartbeat();
            Answer::Ok
        }
        [b"SADD", b"realmd:gs", member] if *member == server => Answer::Int(1),
        [b"LPOP", key] if own(key, b"realmd:gsq:") => Answer::Bulk(shard.next_request()),
        [b"SET", key, packet, b"PX", _] if key.starts_with(b"realmd:gsreply:") => {
            match wire::reply(packet) {
                Some(reply) => {
                    shard.reply(reply);
                    Answer::Ok
                }
                None => refuse("unreadable game reply"),
            }
        }
        [b"RPUSH", b"realmd:gsev", packets @ ..] if !packets.is_empty() => {
            for packet in packets {
                match wire::event(packet) {
                    Some(event) => shard.event(event),
                    None => return refuse("unreadable game event"),
                }
            }
            Answer::Int(packets.len())
        }
        [b"LTRIM", b"realmd:gsev", _, _] => Answer::Ok,
        [b"EXPIRE", b"realmd:gsev", _] => Answer::Int(1),
        [b"MGET", version_key, save_key] => match identity(save_key, version_key) {
            Some(key) => {
                let (version, save) = shard.load(&key).unzip();
                Answer::Array(vec![version.map(|v| v.to_string().into_bytes()), save])
            }
            None => refuse("unexpected character keys"),
        },
        [b"HGET", key, b"head"] if key.starts_with(b"realmd:soj:") => Answer::Bulk(
            shard
                .sale_head()
                .map(|(sales, walks)| format!("{sales}:{walks}").into_bytes()),
        ),
        [b"HMGET", key, sales @ ..] if key.starts_with(b"realmd:soj:") => Answer::Array(
            sales
                .iter()
                .map(|sale| {
                    let walks = shard.walks_at(number(sale)?)?;
                    Some(walks.to_string().into_bytes())
                })
                .collect(),
        ),
        [b"EVAL", script, keys, rest @ ..] => eval(shard, script, keys, rest).await,
        [name, ..] => {
            let name = String::from_utf8_lossy(&name[..name.len().min(MAX_LINE)]);
            tracing::warn!(gsid = %shard.gsid, command = %name.escape_debug(),
                "the engine sent an unknown command");
            Answer::Error("unknown command")
        }
        [] => refuse("empty command"),
    }
}

fn refuse(problem: &'static str) -> Answer {
    tracing::warn!("engine store: {problem}");
    Answer::Error(problem)
}

async fn eval(shard: &Shard, script: &[u8], keys: &[u8], rest: &[&[u8]]) -> Answer {
    let digest: String = Sha256::digest(script)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let request = match (digest.as_str(), number::<usize>(keys), rest) {
        (
            SAVE_SCRIPT,
            Some(SAVE_KEYS),
            [
                save_key,
                version_key,
                _,
                _,
                expected,
                _,
                _,
                snapshot,
                original,
            ],
        ) => save_request(save_key, version_key, expected, snapshot, original),
        (
            SALE_SCRIPT,
            Some(SALE_KEYS),
            [
                save_key,
                version_key,
                _,
                _,
                _,
                expected,
                _,
                _,
                snapshot,
                original,
                _,
                id,
                weight,
                _,
            ],
        ) if *weight == SALE_WEIGHT => {
            let sale = sale_id(id);
            save_request(save_key, version_key, expected, snapshot, original)
                .filter(|_| sale.is_some())
                .map(|request| SaveRequest { sale, ..request })
        }
        _ => {
            tracing::error!(gsid = %shard.gsid,
                "the engine sent an unknown script: its version differs from the supported one");
            return Answer::Error("unknown script");
        }
    };
    let Some(request) = request else {
        return refuse("unexpected save arguments");
    };
    match shard.save(request).await {
        SaveAnswer::Stored(version) => Answer::Bulk(Some(version.to_string().into_bytes())),
        SaveAnswer::Stale => Answer::Bulk(None),
        SaveAnswer::Failed => Answer::Error("save not committed"),
    }
}

fn save_request(
    save_key: &[u8],
    version_key: &[u8],
    expected: &[u8],
    snapshot: &[u8],
    original: &[u8],
) -> Option<SaveRequest> {
    Some(SaveRequest {
        key: identity(save_key, version_key)?,
        expected: number(expected)?,
        original: original.to_vec(),
        snapshot: snapshot.to_vec(),
        sale: None,
    })
}

/// The character both keys name.
fn identity(save_key: &[u8], version_key: &[u8]) -> Option<CharacterKey> {
    let text = std::str::from_utf8(save_key).ok()?;
    let (account, character) = text.strip_prefix("realmd:char:")?.split_once(':')?;
    let expected = format!("realmd:charver:{account}/{character}");
    (version_key == expected.as_bytes()).then(|| (account.to_owned(), character.to_owned()))
}

/// `id:` and 32 hexadecimal digits.
fn sale_id(field: &[u8]) -> Option<u128> {
    let digits = std::str::from_utf8(field).ok()?.strip_prefix("id:")?;
    u128::from_str_radix(digits, 16).ok()
}

fn number<T: std::str::FromStr>(bytes: &[u8]) -> Option<T> {
    std::str::from_utf8(bytes).ok()?.parse().ok()
}
