//! Runs the engine process of one logical server and restarts it when it ends.

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use realm_platform::process::ManagedProcess;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::shard::{EngineOrder, SEATS_PER_GAME, Shard};

/// Every game id the engine accepts: it ends itself when they are used up and no game is left.
const GAME_IDS: u16 = 65534;
/// Time for the final saves after the engine was asked to stop.
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(30);
const FIRST_RESTART: Duration = Duration::from_secs(1);
const LONGEST_RESTART: Duration = Duration::from_secs(60);
/// An engine that ran this long is restarted quickly again.
const STABLE_RUN: Duration = Duration::from_secs(60);
const MAX_LOG_LINE: u64 = 1024;

#[derive(Clone)]
pub(crate) struct Launch {
    pub(crate) program: PathBuf,
    pub(crate) game_dir: PathBuf,
    pub(crate) work_dir: PathBuf,
    pub(crate) game_slots: u32,
    pub(crate) soj_threshold: Option<u32>,
    pub(crate) extra_args: Vec<String>,
}

impl Launch {
    fn args(&self, shard: &Shard, store: SocketAddr) -> Vec<OsString> {
        let listen = shard.engine_address.to_string();
        let mut args: Vec<OsString> = ["serve-realm", "--data-dir"].map(Into::into).into();
        args.push(self.game_dir.clone().into());
        for (option, value) in [
            ("--store", store.to_string()),
            ("--listen", listen.clone()),
            ("--advertise", listen),
            ("--gsid", shard.gsid.to_string()),
            ("--game-id", "1".to_owned()),
            ("--game-count", GAME_IDS.to_string()),
            ("--game-slots", self.game_slots.to_string()),
            ("--seats", SEATS_PER_GAME.to_string()),
        ] {
            args.extend([option.into(), value.into()]);
        }
        let flags = [
            "--live-world",
            "--write-saves",
            "--huffman",
            "--exit-on-input-end",
        ];
        args.extend(flags.map(Into::into));
        if let Some(threshold) = self.soj_threshold {
            args.extend(["--soj-threshold".into(), threshold.to_string().into()]);
        }
        args.extend(self.extra_args.iter().map(Into::into));
        args
    }
}

pub(crate) async fn supervise(
    launch: Launch,
    shard: Arc<Shard>,
    store: SocketAddr,
    stop: CancellationToken,
) {
    // The engine reads the Stone of Jordan count when a game starts, so it has to be known.
    let mut seeded = shard.seeded.subscribe();
    tokio::select! {
        () = stop.cancelled() => return,
        _ = seeded.wait_for(|&seeded| seeded) => {}
    }
    let mut orders = shard.orders.subscribe();
    // The newest restart order an engine has been ended for.
    let mut carried_out = None;
    let ordered = |order: &EngineOrder, carried_out: Option<u64>| {
        order.stop || (order.restart.is_some() && order.restart != carried_out)
    };
    let mut delay = FIRST_RESTART;
    while !stop.is_cancelled() {
        // No engine runs here, so whatever asked for the old one to end has been done.
        let order = *orders.borrow_and_update();
        if let Some(number) = order.restart
            && carried_out != Some(number)
        {
            carried_out = Some(number);
            shard.carried_out(number);
        }
        if order.stop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = orders.changed() => {}
            }
            delay = FIRST_RESTART;
            continue;
        }
        let started = Instant::now();
        let args = launch.args(&shard, store);
        match ManagedProcess::spawn_captured(&launch.program, args, &launch.work_dir) {
            Ok((mut process, stdout, stderr)) => {
                tracing::info!(gsid = %shard.gsid, "game engine started");
                shard.engine_started(process.id());
                tokio::spawn(forward(stdout, shard.clone()));
                tokio::spawn(forward(stderr, shard.clone()));
                let exit = tokio::select! {
                    exit = process.wait() => Some(exit),
                    () = stop.cancelled() => None,
                    _ = orders.wait_for(|order| ordered(order, carried_out)) => None,
                };
                let Some(exit) = exit else {
                    shard.engine_closing();
                    match process.stop(STOP_GRACE).await {
                        Ok(outcome) => {
                            tracing::info!(gsid = %shard.gsid, ?outcome, "game engine stopped");
                        }
                        Err(error) => {
                            tracing::error!(gsid = %shard.gsid, %error, "cannot stop the engine");
                        }
                    }
                    // At the program's end the caller forgets the games, after the last saves.
                    if stop.is_cancelled() {
                        return;
                    }
                    shard.engine_gone().await;
                    delay = FIRST_RESTART;
                    continue;
                };
                match exit {
                    Ok(status) => {
                        tracing::warn!(
                            gsid = %shard.gsid,
                            %status,
                            listen = %shard.engine_address,
                            "game engine exited; if that port is taken, change worker.engine_listen"
                        );
                    }
                    Err(error) => tracing::error!(gsid = %shard.gsid, %error, "lost the engine"),
                }
                shard.engine_gone().await;
            }
            Err(error) => {
                tracing::error!(gsid = %shard.gsid, %error, "cannot start the game engine");
            }
        }
        if started.elapsed() >= STABLE_RUN {
            delay = FIRST_RESTART;
        }
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(delay) => {}
            _ = orders.changed() => {}
        }
        delay = (delay * 2).min(LONGEST_RESTART);
    }
}

/// The engine prints this for every compressed block of the game files it reads: tens of
/// thousands of lines after a few joins, which would bury the log.
const ENGINE_NOISE: &[u8] = b"PKLib MPQ header detected";

/// Puts the engine's output into our log, one bounded line at a time.
async fn forward(output: impl AsyncRead + Unpin, shard: Arc<Shard>) {
    let mut output = BufReader::new(output);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut output)
            .take(MAX_LOG_LINE)
            .read_until(b'\n', &mut line)
            .await
        {
            Ok(0) => return,
            Ok(_) if line.starts_with(ENGINE_NOISE) => {}
            Ok(_) => tracing::info!(
                gsid = %shard.gsid,
                "engine: {}",
                String::from_utf8_lossy(&line).trim_end()
            ),
            Err(error) => {
                tracing::warn!(gsid = %shard.gsid, %error, "cannot read the engine's output");
                return;
            }
        }
    }
}
