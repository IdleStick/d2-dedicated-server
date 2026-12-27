use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! uuid_id {
    ($(#[$meta:meta])* $name:ident, $generate:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            #[allow(
                clippy::new_without_default,
                reason = "a `default()` would hide that a fresh identity is generated"
            )]
            pub fn new() -> Self {
                Self(Uuid::$generate())
            }
        }

        impl From<Uuid> for $name {
            fn from(id: Uuid) -> Self {
                Self(id)
            }
        }

        impl From<$name> for Uuid {
            fn from(id: $name) -> Self {
                id.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                text.parse().map(Self)
            }
        }
    };
}

uuid_id!(AccountId, now_v7);
uuid_id!(CharacterId, now_v7);
uuid_id!(GameId, now_v7);
uuid_id!(WorkerId, now_v7);
uuid_id!(EventId, now_v7);
uuid_id!(
    /// Random (v4) rather than time-ordered: a ticket authorizes a connection, so it must not be
    /// guessable from when it was issued.
    RouteTicketId,
    new_v4
);

/// Stable identity of a logical game server. Bounded so that it fits a PostgreSQL `INTEGER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "i64", into = "i64")]
pub struct Gsid(i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("GSID must be between 1 and {max}, got {0}", max = i32::MAX)]
pub struct InvalidGsid(pub i64);

impl Gsid {
    pub fn new(value: i64) -> Result<Self, InvalidGsid> {
        match i32::try_from(value) {
            Ok(id) if id > 0 => Ok(Self(id)),
            _ => Err(InvalidGsid(value)),
        }
    }

    pub fn get(self) -> i32 {
        self.0
    }
}

impl TryFrom<i64> for Gsid {
    type Error = InvalidGsid;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Gsid> for i64 {
    fn from(gsid: Gsid) -> Self {
        gsid.0.into()
    }
}

impl fmt::Display for Gsid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gsid_is_validated_including_on_deserialize() {
        let max = i64::from(i32::MAX);
        assert_eq!(Gsid::new(1).map(Gsid::get), Ok(1));
        assert_eq!(Gsid::new(max).map(Gsid::get), Ok(i32::MAX));
        for bad in [-1, 0, max + 1] {
            assert_eq!(Gsid::new(bad), Err(InvalidGsid(bad)));
            assert!(serde_json::from_str::<Gsid>(&bad.to_string()).is_err());
        }
        assert_eq!(serde_json::from_str::<Gsid>("7").ok(), Gsid::new(7).ok());
    }

    #[test]
    fn id_versions_and_text_round_trip() {
        assert_eq!(Uuid::from(AccountId::new()).get_version_num(), 7);
        assert_eq!(Uuid::from(RouteTicketId::new()).get_version_num(), 4);
        let id = GameId::new();
        assert_eq!(id.to_string().parse(), Ok(id));
    }
}
