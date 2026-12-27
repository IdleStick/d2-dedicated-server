//! Engine-independent domain model of the realm.

mod compatibility;
mod dclone;
mod events;
mod ids;
mod modes;

pub use compatibility::{CharacterEligibility, GameRequirements, JoinRejection, check_join};
pub use dclone::{
    ActivationRule, DCloneActivation, DCloneProgress, DCloneTransaction, SaleOutcome,
    record_soj_sale,
};
pub use events::{EventPayload, GameEvent, PayloadVersion, UnsupportedPayloadVersion};
pub use ids::{
    AccountId, CharacterId, EventId, GameId, Gsid, InvalidGsid, RouteTicketId, WorkerId,
};
pub use modes::{CharacterMode, Difficulty, Edition, ModeCombination, Progression, UnknownVariant};
