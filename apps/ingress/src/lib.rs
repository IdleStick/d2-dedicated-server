//! The public game endpoint: admits a client by its route ticket and relays it to the engine.
//! It does not simulate gameplay.

mod limits;
mod redeem;
mod relay;
mod server;
mod sessions;

use std::sync::Arc;

use realm_internal_api::ControlClient;
use realm_service::{AppContext, AppError, PublicPort, bind_public};

use crate::limits::Limits;

/// Serves the game port until `context` is shut down.
pub async fn run(context: AppContext) -> Result<(), AppError> {
    let control = ControlClient::new(
        &context.config.internal.control_url,
        context.internal_token(),
    )?;
    let address = context.config.network.ingress_bind;
    let Some(listener) = bind_public(&context, PublicPort::Game, address).await else {
        return Ok(());
    };
    tracing::info!(address = %listener.local_addr()?, "game ingress listening");
    let control = Arc::new(control);
    let sessions = Arc::default();
    tokio::join!(
        sessions::sync(
            Arc::clone(&sessions),
            Arc::clone(&control),
            context.shutdown.clone(),
        ),
        server::serve(
            listener,
            control,
            sessions,
            Limits::default(),
            context.shutdown,
        ),
    );
    Ok(())
}
