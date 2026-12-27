//! The ladder's seasons and boards, and the reset.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use realm_domain::{CharacterMode, Edition};
use realm_persistence::{LadderEntry, LadderRepository};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use super::{Admin, Failure, Input, done};
use crate::season::ResetError;

/// The rows of a board that the pages show.
const BOARD_ROWS: u32 = 100;

#[derive(Serialize)]
pub(super) struct Ladder {
    season: Season,
    /// When the clock resets it; `None`: only by hand.
    #[serde(with = "time::serde::rfc3339::option")]
    next_reset: Option<OffsetDateTime>,
    running: bool,
    last_reset: Option<LastReset>,
    /// False with the owner's own database: a reset then has to be confirmed as one without backup.
    backups: bool,
    past: Vec<PastSeason>,
}

#[derive(Serialize)]
struct Season {
    number: i32,
    #[serde(with = "time::serde::rfc3339")]
    started_at: OffsetDateTime,
}

#[derive(Serialize)]
struct LastReset {
    #[serde(with = "time::serde::rfc3339")]
    at: OffsetDateTime,
    failed: Option<&'static str>,
}

#[derive(Serialize)]
struct PastSeason {
    number: i32,
    #[serde(with = "time::serde::rfc3339")]
    started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    ended_at: OffsetDateTime,
}

pub(super) async fn read(State(admin): State<Arc<Admin>>) -> Result<Json<Ladder>, Failure> {
    let store = &admin.control.store;
    let seasons = &admin.seasons;
    let (season, next_reset) = match seasons.months {
        Some(months) => {
            let (season, due, _) = store.season_end(months.get()).await?;
            (season, Some(due))
        }
        None => (store.season().await?, None),
    };
    let past = store.past_seasons().await?;
    Ok(Json(Ladder {
        season: Season {
            number: season.number,
            started_at: season.started_at,
        },
        next_reset,
        running: seasons.running(),
        last_reset: seasons.last().map(|last| LastReset {
            at: last.at,
            failed: last.failed,
        }),
        backups: seasons.backups_supported(),
        past: past
            .into_iter()
            .map(|past| PastSeason {
                number: past.number,
                started_at: past.started_at,
                ended_at: past.ended_at,
            })
            .collect(),
    }))
}

#[derive(Deserialize)]
pub(super) struct Board {
    /// Absent: the running season.
    season: Option<i32>,
    edition: Edition,
    mode: CharacterMode,
}

#[derive(Serialize)]
pub(super) struct Row {
    rank: u32,
    name: String,
    class: u8,
    level: u8,
    experience: u32,
    dead: bool,
}

pub(super) async fn board(
    State(admin): State<Arc<Admin>>,
    Query(board): Query<Board>,
) -> Result<Json<Vec<Row>>, Failure> {
    let store = &admin.control.store;
    let Board {
        season,
        edition,
        mode,
    } = board;
    let entries: Vec<LadderEntry> = match season {
        Some(number) if number != store.season().await?.number => {
            store.standings(number, edition, mode, BOARD_ROWS).await?
        }
        _ => store.ladder(edition, mode, None, BOARD_ROWS).await?,
    };
    Ok(Json(
        (1..)
            .zip(entries)
            .map(|(rank, entry)| Row {
                rank,
                name: entry.name,
                class: entry.class,
                level: entry.level,
                experience: entry.experience,
                dead: entry.dead,
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub(super) struct Reset {
    /// The owner knows that there will be no backup.
    without_backup: bool,
}

pub(super) async fn reset(
    State(admin): State<Arc<Admin>>,
    Input(request): Input<Reset>,
) -> Result<Json<Value>, Failure> {
    admin
        .seasons
        .start(request.without_backup)
        .map_err(|error| match error {
            ResetError::AlreadyRunning => Failure::Conflict("reset_running"),
            ResetError::NeedsConfirmation => Failure::Conflict("backup_confirmation_needed"),
            error => Failure::unavailable(error),
        })?;
    Ok(done())
}
