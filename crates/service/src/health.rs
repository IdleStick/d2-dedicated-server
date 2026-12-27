//! `/healthz` says the process is up; `/readyz` says its database answers and players can connect.

use std::io;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use realm_persistence::PgStore;
use serde::Serialize;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::causes::with_causes;
use crate::ports::{ClosedPorts, PublicPort};

const SERVICE: &str = "sanctuary";
/// Short enough that a probe of a hung database still answers a supervisor in time.
const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Serialize)]
struct Liveness {
    service: &'static str,
    version: &'static str,
    status: &'static str,
}

#[derive(Serialize)]
struct Readiness {
    service: &'static str,
    status: &'static str,
    dependencies: Vec<DependencyStatus>,
}

#[derive(Serialize)]
struct DependencyStatus {
    name: &'static str,
    status: &'static str,
}

#[derive(Clone)]
struct Checked {
    postgres: Option<PgStore>,
    closed_ports: ClosedPorts,
}

/// Serves the health endpoints until `shutdown`. `postgres` is absent when no role uses it.
pub async fn serve_health(
    listener: TcpListener,
    postgres: Option<PgStore>,
    closed_ports: ClosedPorts,
    shutdown: CancellationToken,
) -> io::Result<()> {
    let router = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .with_state(Checked {
            postgres,
            closed_ports,
        });
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await
}

async fn healthz() -> Json<Liveness> {
    Json(Liveness {
        service: SERVICE,
        version: env!("CARGO_PKG_VERSION"),
        status: "alive",
    })
}

async fn readyz(State(checked): State<Checked>) -> (StatusCode, Json<Readiness>) {
    let mut dependencies = Vec::new();
    if let Some(store) = checked.postgres {
        dependencies.push(probe(&store).await);
    }
    // Listed only while missing: with `--only`, this process may not be the one that opens them.
    let closed = PublicPort::ALL
        .into_iter()
        .filter(|&port| checked.closed_ports.contains(port));
    dependencies.extend(closed.map(|port| DependencyStatus {
        name: port.name(),
        status: "down",
    }));
    let (code, status) = if dependencies.iter().all(|d| d.status == "up") {
        (StatusCode::OK, "ready")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not_ready")
    };
    let body = Readiness {
        service: SERVICE,
        status,
        dependencies,
    };
    (code, Json(body))
}

// The reason for a failure goes to the log only: error text can reveal internal addresses.
async fn probe(store: &PgStore) -> DependencyStatus {
    let failure = match tokio::time::timeout(CHECK_TIMEOUT, store.ping()).await {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(with_causes(&error)),
        Err(elapsed) => Some(with_causes(&elapsed)),
    };
    let status = match failure {
        None => "up",
        Some(error) => {
            tracing::warn!(dependency = "postgres", %error, "dependency check failed");
            "down"
        }
    };
    DependencyStatus {
        name: "postgres",
        status,
    }
}

#[cfg(test)]
mod tests;
