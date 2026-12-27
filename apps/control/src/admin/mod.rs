//! The admin API of `docs/ADMIN_API.md` and the pages that use it, on `[admin] bind`.

mod backups;
mod change;
mod import;
mod item_check;
mod join_file;
mod ladder;
mod metrics;
mod pages;
mod problems;
mod read;
mod removed;
mod settings;
mod shutdown;
#[cfg(test)]
mod tests;
mod update;

use std::io;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, FromRequest, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use realm_persistence::{NewAuditEntry, PersistenceError};
use realm_service::{AppContext, with_causes};
use serde_json::json;
use time::OffsetDateTime;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::control::Control;
use crate::season::Seasons;
use crate::update::Updater;

/// Far above the largest request, the settings.
const MAX_BODY_LEN: usize = 64 * 1024;
/// Every change carries it: another site's page cannot send it without being asked first.
const CHANGE_HEADER: &str = "x-sanctuary";
/// Who every change made here is recorded as: the pages have no login.
const ACTOR: &str = "sanctuary";
const PAGE_HEADERS: [(header::HeaderName, &str); 4] = [
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
         font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; \
         form-action 'self'",
    ),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "no-referrer"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
];

pub(crate) struct Admin {
    control: Arc<Control>,
    context: AppContext,
    executable: PathBuf,
    started_at: OffsetDateTime,
    /// One writer of the configuration file at a time.
    settings_file: tokio::sync::Mutex<()>,
    pub(crate) seasons: Arc<Seasons>,
    updater: Arc<Updater>,
    /// The load of the last day, from the sampler of [`serve`].
    metrics: metrics::Metrics,
    pc_memory_total_mb: AtomicU32,
}

impl Admin {
    pub(crate) fn new(
        control: Arc<Control>,
        context: AppContext,
        updater: Arc<Updater>,
    ) -> io::Result<Arc<Self>> {
        let realm = &context.config.realm;
        let seasons = Arc::new(Seasons::new(
            control.clone(),
            context.backups().cloned(),
            realm.ladder_season_months,
            realm.ladder_reset_without_backup,
        ));
        Ok(Arc::new(Self {
            seasons,
            updater,
            control,
            executable: std::env::current_exe()?,
            started_at: context.started_at().unwrap_or_else(OffsetDateTime::now_utc),
            context,
            settings_file: tokio::sync::Mutex::default(),
            metrics: metrics::Metrics::new(),
            pc_memory_total_mb: AtomicU32::new(0),
        }))
    }
}

pub(crate) async fn serve(
    listener: TcpListener,
    admin: Arc<Admin>,
    shutdown: CancellationToken,
) -> io::Result<()> {
    tokio::spawn(metrics::run(admin.clone(), shutdown.clone()));
    axum::serve(listener, router(admin))
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await
}

fn router(admin: Arc<Admin>) -> Router {
    Router::new()
        .route("/api/overview", get(read::overview))
        .route("/api/metrics", get(metrics::read))
        .route("/api/servers", get(read::servers))
        .route("/api/games", get(read::games))
        .route("/api/accounts", get(read::accounts))
        .route("/api/accounts/{id}", get(read::account))
        .route("/api/accounts/by-name/{name}", get(read::account_by_name))
        .route("/api/characters", get(read::characters))
        .route("/api/characters/{id}", get(read::character))
        .route("/api/bans", get(read::bans).post(change::ban))
        .route("/api/accounts/{id}/removed", get(removed::list))
        .route("/api/characters/{id}/bring-back", post(removed::bring_back))
        .route("/api/ladder", get(ladder::read))
        .route("/api/ladder/board", get(ladder::board))
        .route("/api/ladder/reset", post(ladder::reset))
        .route("/api/audit", get(read::audit))
        .route("/api/player-history", get(read::player_history))
        .route("/api/kicks", post(change::kick))
        .route("/api/bans/{id}/lift", post(change::lift_ban))
        .route("/api/accounts/{id}/password", post(change::set_password))
        .route(
            "/api/accounts/{id}/chat-moderator",
            post(change::set_chat_moderator),
        )
        .route("/api/characters/{id}/restore", post(change::restore))
        .route("/api/servers/{gsid}/name", post(change::rename_server))
        .route("/api/import/accounts", post(import::account))
        .route("/api/import/characters", post(import::character))
        .route("/api/join-file", get(join_file::download))
        .route("/api/settings", get(settings::read).put(settings::write))
        .route(
            "/api/startup",
            get(settings::startup).put(settings::set_startup),
        )
        .route("/api/backups", get(backups::list).post(backups::create))
        .route("/api/backups/{name}/restore", post(backups::restore))
        .route("/api/update", get(update::read))
        .route("/api/update/check", post(update::check))
        .route("/api/update/download", post(update::download))
        .route("/api/update/dismiss", post(update::dismiss))
        .route("/api/restart", post(change::restart))
        .route("/api/stop", post(change::stop))
        .route(
            "/api/shutdown",
            post(shutdown::plan).delete(shutdown::cancel),
        )
        .fallback(pages::serve)
        .layer(DefaultBodyLimit::max(MAX_BODY_LEN))
        .layer(middleware::from_fn(guard))
        .with_state(admin)
}

/// Turns away requests that another web site could make a browser send, and marks every answer.
async fn guard(request: Request, next: Next) -> Response {
    let changes = !matches!(*request.method(), Method::GET | Method::HEAD);
    let api = request.uri().path().starts_with("/api/");
    let allowed = from_this_computer(request.headers())
        && (!changes
            || request.headers().get(CHANGE_HEADER) == Some(&HeaderValue::from_static("1")));
    let mut response = match allowed {
        true => next.run(request).await,
        false => Failure::NotAllowed.into_response(),
    };
    let headers = response.headers_mut();
    for (name, value) in PAGE_HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    if api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// The `Host` must name this computer, since a name of someone else's could be rebound to it, and
/// an `Origin`, which browsers add for another site's page, must be the address asked.
fn from_this_computer(headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
    else {
        return false;
    };
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or("", |(address, _)| address),
        None => host.split_once(':').map_or(host, |(name, _)| name),
    };
    let local = name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    local
        && headers.get(header::ORIGIN).is_none_or(|origin| {
            let asked = origin.to_str().ok();
            asked.and_then(|origin| origin.strip_prefix("http://")) == Some(host)
        })
}

/// The errors of the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    Invalid(Option<&'static str>),
    /// An imported save that fails the named check.
    InvalidSave(&'static str),
    NotAllowed,
    NotFound,
    Conflict(&'static str),
    Unavailable,
}

impl Failure {
    /// Logs why, which the caller is not told.
    fn unavailable(error: impl std::error::Error) -> Self {
        tracing::error!(error = %with_causes(&error), "admin request failed");
        Self::Unavailable
    }
}

impl From<PersistenceError> for Failure {
    fn from(error: PersistenceError) -> Self {
        match error {
            PersistenceError::NotFound | PersistenceError::MissingReference { .. } => {
                Self::NotFound
            }
            PersistenceError::LeaseHeld => Self::Conflict("character_in_use"),
            error => Self::unavailable(error),
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let (status, code) = match self {
            Self::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::InvalidSave(_) => (StatusCode::BAD_REQUEST, "invalid_save"),
            Self::NotAllowed => (StatusCode::FORBIDDEN, "not_allowed"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Self::Conflict(code) => (StatusCode::CONFLICT, code),
            Self::Unavailable => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
        };
        let mut body = json!({ "error": code });
        if let Self::Invalid(Some(field)) | Self::InvalidSave(field) = self {
            body["field"] = field.into();
        }
        (status, Json(body)).into_response()
    }
}

/// A JSON body, whose faults are answered in the API's form.
struct Input<T>(T);

impl<S: Send + Sync, T> FromRequest<S> for Input<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
{
    type Rejection = Failure;

    async fn from_request(request: Request, state: &S) -> Result<Self, Failure> {
        let Json(value) = Json::from_request(request, state)
            .await
            .map_err(|_| Failure::Invalid(None))?;
        Ok(Self(value))
    }
}

/// An id from a path; what is not one names nothing.
fn path_id<T: std::str::FromStr>(text: &str) -> Result<T, Failure> {
    text.parse().map_err(|_| Failure::NotFound)
}

pub(crate) fn audit_entry(
    action: &str,
    target_type: &str,
    target_id: impl ToString,
    target_name: Option<&str>,
    reason: Option<&str>,
) -> NewAuditEntry {
    NewAuditEntry {
        actor: ACTOR.to_owned(),
        action: action.to_owned(),
        target_type: target_type.to_owned(),
        target_id: target_id.to_string(),
        reason: reason.map(str::to_owned),
        expires_at: None,
        metadata: json!({ "target_name": target_name }),
    }
}

/// The empty answer of a change.
fn done() -> Json<serde_json::Value> {
    Json(json!({}))
}
