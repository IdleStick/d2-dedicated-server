//! How busy the computer and Sanctuary are over the last day, for the graphs of the overview.
//! Kept in memory only: it is lost at a restart, which the graphs accept.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::{Query, State};
use realm_platform::usage::Sampler;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio::time::{MissedTickBehavior, interval};
use tokio_util::sync::CancellationToken;

use super::read::rfc3339;
use super::{Admin, Failure};
use crate::directory::MEGABYTE;

pub(super) const SAMPLE_INTERVAL: Duration = Duration::from_secs(10);
const KEPT: Duration = Duration::from_secs(24 * 60 * 60);
const CAPACITY: usize = (KEPT.as_secs() / SAMPLE_INTERVAL.as_secs()) as usize;
/// The most points an answer holds, so that the pages draw the same weight for any range.
const MAX_POINTS: usize = 360;

/// One look. Small on purpose: a day of them is kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Sample {
    /// Seconds since 1970.
    pub(super) at: i64,
    pub(super) cpu_percent: f32,
    pub(super) sanctuary_cpu_percent: f32,
    pub(super) sanctuary_memory_mb: u32,
    /// What the game engines report; `None` when none does.
    pub(super) games_memory_mb: Option<u32>,
    pub(super) pc_memory_mb: u32,
}

/// The newest samples, oldest first.
pub(super) struct Ring(VecDeque<Sample>);

impl Ring {
    fn new() -> Self {
        Self(VecDeque::with_capacity(CAPACITY))
    }

    fn push(&mut self, sample: Sample) {
        if self.0.len() == CAPACITY {
            self.0.pop_front();
        }
        self.0.push_back(sample);
    }
}

pub(super) struct Metrics {
    ring: Mutex<Ring>,
}

impl Metrics {
    pub(super) fn new() -> Self {
        Self {
            ring: Mutex::new(Ring::new()),
        }
    }

    pub(super) fn push(&self, sample: Sample) {
        self.ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(sample);
    }

    fn since(&self, from: i64) -> Vec<Sample> {
        let ring = self
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ring.0.iter().filter(|s| s.at >= from).copied().collect()
    }
}

/// Takes a sample every [`SAMPLE_INTERVAL`] until `shutdown`.
pub(super) async fn run(admin: Arc<Admin>, shutdown: CancellationToken) {
    let mut sampler = Sampler::new(std::process::id());
    let mut ticks = interval(SAMPLE_INTERVAL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // The first tick is now, with no load to measure yet.
    ticks.tick().await;
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticks.tick() => {}
        }
        let games = admin
            .control
            .directory()
            .memory(tokio::time::Instant::now())
            .used;
        // The look reads the whole process table, which is not for the runtime's threads.
        let state_dir = admin.context.state_dir().to_owned();
        let Ok((reading, back)) = tokio::task::spawn_blocking(move || {
            (
                sampler.read(database_server(&state_dir).as_slice()),
                sampler,
            )
        })
        .await
        else {
            tracing::error!("the load sampler stopped");
            return;
        };
        sampler = back;
        let mb = |bytes: u64| u32::try_from(bytes / MEGABYTE).unwrap_or(u32::MAX);
        admin.metrics.push(Sample {
            at: OffsetDateTime::now_utc().unix_timestamp(),
            cpu_percent: reading.cpu_percent,
            sanctuary_cpu_percent: reading.own_cpu_percent,
            sanctuary_memory_mb: mb(reading.own_memory),
            games_memory_mb: games.map(mb),
            pc_memory_mb: mb(reading.used_memory),
        });
        admin.pc_memory_total_mb.store(
            mb(reading.total_memory),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

/// The managed PostgreSQL is started by `pg_ctl`, which leaves, so it is no child of ours: its
/// lock file names it. None when the database is another server's.
fn database_server(state_dir: &Path) -> Option<u32> {
    let lock = fs::read_to_string(state_dir.join("postgres/data/postmaster.pid")).ok()?;
    lock.lines().next()?.trim().parse().ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
enum Range {
    #[default]
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "6h")]
    SixHours,
    #[serde(rename = "24h")]
    Day,
}

impl Range {
    const fn seconds(self) -> i64 {
        match self {
            Self::Hour => 3600,
            Self::SixHours => 6 * 3600,
            Self::Day => 24 * 3600,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Params {
    range: Option<String>,
}

impl Params {
    fn range(&self) -> Result<Range, Failure> {
        match self.range.as_deref() {
            None => Ok(Range::default()),
            Some(text) => {
                serde_json::from_value(text.into()).map_err(|_| Failure::Invalid(Some("range")))
            }
        }
    }
}

#[derive(Serialize)]
pub(super) struct Point {
    at: String,
    cpu_percent: f32,
    sanctuary_cpu_percent: f32,
    sanctuary_memory_mb: u32,
    games_memory_mb: Option<u32>,
    pc_memory_mb: u32,
}

#[derive(Serialize)]
pub(super) struct Answer {
    /// Seconds between two points.
    interval_seconds: u64,
    pc_memory_total_mb: u32,
    memory_limit_mb: u32,
    samples: Vec<Point>,
}

/// Averages runs of `per` samples into one point each, stamped with the run's last time; the
/// newest run may be shorter. Memory of the games is averaged over the samples that have it.
fn downsample(samples: &[Sample], per: usize) -> Vec<Sample> {
    samples
        .chunks(per.max(1))
        .map(|run| {
            let n = run.len() as f32;
            let mean = |f: fn(&Sample) -> f32| run.iter().map(f).sum::<f32>() / n;
            let known: Vec<u32> = run.iter().filter_map(|s| s.games_memory_mb).collect();
            Sample {
                at: run[run.len() - 1].at,
                cpu_percent: mean(|s| s.cpu_percent),
                sanctuary_cpu_percent: mean(|s| s.sanctuary_cpu_percent),
                sanctuary_memory_mb: mean(|s| s.sanctuary_memory_mb as f32).round() as u32,
                games_memory_mb: (!known.is_empty()).then(|| {
                    (known.iter().map(|&m| f64::from(m)).sum::<f64>() / known.len() as f64).round()
                        as u32
                }),
                pc_memory_mb: mean(|s| s.pc_memory_mb as f32).round() as u32,
            }
        })
        .collect()
}

pub(super) async fn read(
    State(admin): State<Arc<Admin>>,
    Query(params): Query<Params>,
) -> Result<Json<Answer>, Failure> {
    let range = params.range()?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let samples = admin.metrics.since(now - range.seconds());
    let per = samples.len().div_ceil(MAX_POINTS);
    let samples = downsample(&samples, per);
    let points = samples
        .iter()
        .map(|s| {
            Ok(Point {
                at: rfc3339(
                    OffsetDateTime::from_unix_timestamp(s.at).map_err(Failure::unavailable)?,
                )?,
                cpu_percent: s.cpu_percent,
                sanctuary_cpu_percent: s.sanctuary_cpu_percent,
                sanctuary_memory_mb: s.sanctuary_memory_mb,
                games_memory_mb: s.games_memory_mb,
                pc_memory_mb: s.pc_memory_mb,
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Json(Answer {
        interval_seconds: SAMPLE_INTERVAL.as_secs() * per.max(1) as u64,
        pc_memory_total_mb: admin
            .pc_memory_total_mb
            .load(std::sync::atomic::Ordering::Relaxed),
        memory_limit_mb: admin.context.config.worker.memory_limit_mb,
        samples: points,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64, cpu: f32, games: Option<u32>) -> Sample {
        Sample {
            at,
            cpu_percent: cpu,
            sanctuary_cpu_percent: cpu / 2.0,
            sanctuary_memory_mb: 100,
            games_memory_mb: games,
            pc_memory_mb: 1000,
        }
    }

    #[test]
    fn the_ring_keeps_the_newest_in_order() {
        let mut ring = Ring::new();
        for at in 0..CAPACITY as i64 + 5 {
            ring.push(sample(at, 1.0, None));
        }
        assert_eq!(ring.0.len(), CAPACITY);
        assert_eq!(ring.0.front().unwrap().at, 5);
        assert_eq!(ring.0.back().unwrap().at, CAPACITY as i64 + 4);
        assert!(
            ring.0
                .iter()
                .zip(ring.0.iter().skip(1))
                .all(|(a, b)| a.at < b.at)
        );
    }

    #[test]
    fn a_day_is_8640_samples() {
        assert_eq!(CAPACITY, 8640);
    }

    #[test]
    fn downsampling_averages_each_run() {
        let samples = [
            sample(10, 10.0, Some(100)),
            sample(20, 30.0, None),
            sample(30, 50.0, Some(300)),
        ];
        let out = downsample(&samples, 2);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].at, out[0].cpu_percent), (20, 20.0));
        assert_eq!(out[0].games_memory_mb, Some(100));
        assert_eq!((out[1].at, out[1].cpu_percent), (30, 50.0));
        assert_eq!(downsample(&samples, 1).len(), 3);
        assert!(downsample(&[], 1).is_empty());
    }

    #[test]
    fn a_day_fits_in_few_enough_points() {
        let per = CAPACITY.div_ceil(MAX_POINTS);
        assert!(CAPACITY.div_ceil(per) <= MAX_POINTS);
    }

    #[test]
    fn ranges_parse() {
        let range = |text: Option<&str>| {
            Params {
                range: text.map(str::to_owned),
            }
            .range()
        };
        assert_eq!(range(None), Ok(Range::Hour));
        assert_eq!(range(Some("6h")), Ok(Range::SixHours));
        assert_eq!(range(Some("24h")), Ok(Range::Day));
        assert_eq!(range(Some("2h")), Err(Failure::Invalid(Some("range"))));
        assert_eq!(range(Some("")), Err(Failure::Invalid(Some("range"))));
    }
}
