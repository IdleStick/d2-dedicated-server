//! The HTTP face of [`Control`]: the paths of `control_paths`, behind the internal token.

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use realm_internal_api::{REFUSED_STATUS, control_paths};
use realm_service::with_causes;

use crate::control::{Control, Failure};

/// A save travels as base64 and a report lists every game: both are far below this.
const MAX_BODY_LEN: usize = 1024 * 1024;

macro_rules! handler {
    ($operation:ident) => {
        post(
            |State(control): State<Arc<Control>>, Json(request)| async move {
                control.$operation(request).await.map(Json)
            },
        )
    };
}

pub(crate) fn router(control: Arc<Control>) -> Router {
    Router::new()
        .route(
            control_paths::GAMES,
            get(|State(control): State<Arc<Control>>| async move { Json(control.games()) })
                .merge(handler!(create_game)),
        )
        .route(control_paths::GAME_DETAILS, handler!(game_details))
        .route(control_paths::JOIN, handler!(join_game))
        .route(control_paths::PLAYERS, handler!(set_players))
        .route(control_paths::REDEEM_TICKET, handler!(redeem_ticket))
        .route(control_paths::SYNC, handler!(sync))
        .route(control_paths::WORKER_REPORT, handler!(report_worker))
        .route(control_paths::COMMIT_SAVE, handler!(commit_save))
        .route(
            control_paths::RELEASE_CHARACTER,
            handler!(release_character),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY_LEN))
        .layer(middleware::from_fn_with_state(control.clone(), authorize))
        .with_state(control)
}

async fn authorize(State(control): State<Arc<Control>>, request: Request, next: Next) -> Response {
    let authorization = request.headers().get(header::AUTHORIZATION);
    if !authorization.is_some_and(|value| control.authorizes(value.as_bytes())) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        if let Failure::Refused(refusal) = self {
            let status = StatusCode::from_u16(REFUSED_STATUS).unwrap_or(StatusCode::CONFLICT);
            return (status, Json(refusal)).into_response();
        }
        tracing::error!(error = %with_causes(&self), "request failed");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    }
}
