//! What ingress asks of whoever holds the tickets.

use realm_internal_api::{
    ApiError, ControlClient, RedeemTicket, RedeemedTicket, Refusal as Refused,
};
use realm_service::AppError;

/// The ticket holder could not be asked. Its text must not contain the ticket.
#[derive(Debug, thiserror::Error)]
#[error("cannot redeem tickets")]
pub(crate) struct RedeemError(#[source] pub(crate) AppError);

pub(crate) trait Redeem: Send + Sync + 'static {
    /// Uses up the ticket. `None` when it is unknown, expired or used, belongs to another
    /// character (the name compares without regard to ASCII case) or its holder is banned.
    fn redeem(
        &self,
        ticket: RedeemTicket,
    ) -> impl Future<Output = Result<Option<RedeemedTicket>, RedeemError>> + Send;
}

impl Redeem for ControlClient {
    async fn redeem(&self, ticket: RedeemTicket) -> Result<Option<RedeemedTicket>, RedeemError> {
        match self.redeem_ticket(&ticket).await {
            Ok(redeemed) => Ok(Some(redeemed)),
            Err(ApiError::Refused(Refused::InvalidTicket)) => Ok(None),
            Err(error) => Err(RedeemError(error.into())),
        }
    }
}
