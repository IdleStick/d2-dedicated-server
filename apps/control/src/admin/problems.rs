//! What stops the realm from working, checked against the real files.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::Path;

use realm_config::{AdvertisedAddress, RealmConfig, Source, holds_game, holds_version_check};
use realm_service::{ClosedPorts, PublicPort};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Problem {
    NoGameFolder,
    GameFolderUnusable,
    NoVersionCheckFile,
    EngineMissing,
    EngineDown,
    /// The owner stopped every logical server.
    AllServersStopped,
    NoPublicAddress,
    RealmPortTaken,
    GamePortTaken,
    /// Decided by the directory, which refuses new games for it.
    MemoryLimitReached,
    BackupFailing,
}

/// A folder setting that nobody needs to fill in, and where its files come from instead.
#[derive(Serialize)]
pub(super) struct Included {
    setting: &'static str,
    folder: String,
    found_on_pc: bool,
}

/// The folder settings that are unset while Sanctuary has their files all the same.
pub(super) fn included(config: &RealmConfig, executable: &Path, state_dir: &Path) -> Vec<Included> {
    [
        ("game_dir", config.game_folder(executable)),
        (
            "version_check_dir",
            config.version_check_folder(executable, state_dir),
        ),
    ]
    .into_iter()
    .filter_map(|(setting, place)| Some((setting, place?)))
    .filter(|(_, place)| place.source != Source::Settings)
    .map(|(setting, place)| Included {
        setting,
        folder: place.folder.display().to_string(),
        found_on_pc: place.source == Source::ThisPc,
    })
    .collect()
}

/// Whether this computer sits behind an address translator, where players from outside cannot use
/// the address their connection ends at. Connecting a UDP socket sends nothing.
fn behind_translation() -> bool {
    const ANY_REMOTE: (Ipv4Addr, u16) = (Ipv4Addr::new(192, 0, 2, 1), 9);
    let local = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|socket| socket.connect(ANY_REMOTE).and(socket.local_addr()));
    match local.map(|address| address.ip()) {
        // 100.64.0.0/10 is the space of carrier translators.
        Ok(IpAddr::V4(address)) => {
            address.is_private() || matches!(address.octets(), [100, 64..=127, ..])
        }
        _ => false,
    }
}

pub(super) fn find(
    config: &RealmConfig,
    executable: &Path,
    state_dir: &Path,
    engine_ready: bool,
    closed_ports: &ClosedPorts,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    if closed_ports.contains(PublicPort::Realm) {
        problems.push(Problem::RealmPortTaken);
    }
    if closed_ports.contains(PublicPort::Game) {
        problems.push(Problem::GamePortTaken);
    }
    let game_dir = config.game_path(executable);
    match &game_dir {
        None => problems.push(Problem::NoGameFolder),
        Some(folder) if !holds_game(folder) => problems.push(Problem::GameFolderUnusable),
        Some(_) => {}
    }
    if !config
        .version_check_folder(executable, state_dir)
        .is_some_and(|place| holds_version_check(&place.folder))
    {
        problems.push(Problem::NoVersionCheckFile);
    }
    let engine = config.worker.engine_path(executable);
    // A bare name is looked up on PATH when the engine is started.
    if engine.components().count() > 1 && !engine.is_file() {
        problems.push(Problem::EngineMissing);
    } else if game_dir.is_some() && !engine_ready {
        problems.push(Problem::EngineDown);
    }
    if config.network.advertised_ingress == AdvertisedAddress::Auto && behind_translation() {
        problems.push(Problem::NoPublicAddress);
    }
    problems
}
