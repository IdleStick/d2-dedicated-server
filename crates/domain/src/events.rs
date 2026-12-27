use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{EventId, GameId, Gsid, WorkerId};

/// Durable envelope of a gameplay event. This is the realm's own format, not a claim about any
/// Battle.net wire protocol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameEvent {
    pub event_id: EventId,
    #[serde(with = "time::serde::rfc3339")]
    pub occurred_at: OffsetDateTime,
    pub gsid: Gsid,
    pub game_id: GameId,
    pub worker_id: WorkerId,
    pub payload_version: PayloadVersion,
    /// Carries both `event_type` and `payload`.
    #[serde(flatten)]
    pub payload: EventPayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event_type", content = "payload", rename_all = "snake_case")]
pub enum EventPayload {
    /// One event is one Stone of Jordan sold to a vendor.
    SojSold {},
}

impl EventPayload {
    /// The `event_type` this payload serializes as.
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::SojSold {} => "soj_sold",
        }
    }
}

/// A payload version this build understands; anything else is refused at the boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct PayloadVersion(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("unsupported event payload version {0}")]
pub struct UnsupportedPayloadVersion(pub u32);

impl PayloadVersion {
    pub const CURRENT: Self = Self(1);

    pub fn get(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for PayloadVersion {
    type Error = UnsupportedPayloadVersion;

    fn try_from(version: u32) -> Result<Self, Self::Error> {
        if version != Self::CURRENT.0 {
            return Err(UnsupportedPayloadVersion(version));
        }
        Ok(Self(version))
    }
}

impl From<PayloadVersion> for u32 {
    fn from(version: PayloadVersion) -> Self {
        version.0
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn documented() -> serde_json::Value {
        json!({
            "event_id": "01890a5d-ac96-774b-bcce-b302099a8057",
            "event_type": "soj_sold",
            "occurred_at": "2026-01-02T03:04:05Z",
            "gsid": 3,
            "game_id": "01890a5d-ac96-774b-bcce-b302099a8058",
            "worker_id": "01890a5d-ac96-774b-bcce-b302099a8059",
            "payload_version": 1,
            "payload": {}
        })
    }

    #[test]
    fn round_trips_the_documented_shape() {
        let event: GameEvent = serde_json::from_value(documented()).unwrap();
        assert_eq!(event.payload.event_type(), "soj_sold");
        assert_eq!(serde_json::to_value(&event).unwrap(), documented());
    }

    #[test]
    fn rejects_unsupported_payload_version() {
        let mut json = documented();
        json["payload_version"] = 2.into();
        assert!(serde_json::from_value::<GameEvent>(json).is_err());
    }
}
