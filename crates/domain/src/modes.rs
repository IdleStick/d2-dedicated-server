use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown {type_name} value {value:?}")]
pub struct UnknownVariant {
    pub type_name: &'static str,
    pub value: String,
}

/// Declares a fieldless enum with one text form shared by serde, `as_str` and `FromStr`, so that
/// wire and database spellings cannot drift apart. The calling crate must depend on `serde`.
#[macro_export]
macro_rules! text_enum {
    (
        $(#[$meta:meta])* $name:ident {
            $($(#[$variant_meta:meta])* $variant:ident = $text:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
            ::serde::Serialize, ::serde::Deserialize,
        )]
        pub enum $name {
            $($(#[$variant_meta])* #[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text),+
                }
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = $crate::UnknownVariant;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    _ => Err($crate::UnknownVariant {
                        type_name: stringify!($name),
                        value: text.to_owned(),
                    }),
                }
            }
        }
    };
}

text_enum!(Edition { Classic = "classic", Expansion = "expansion" });
text_enum!(Progression { Ladder = "ladder", NonLadder = "non_ladder" });
text_enum!(CharacterMode { Hardcore = "hardcore", Softcore = "softcore" });
text_enum!(
    /// Ordered from easiest to hardest.
    Difficulty { Normal = "normal", Nightmare = "nightmare", Hell = "hell" }
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ModeCombination {
    pub edition: Edition,
    pub progression: Progression,
    pub character_mode: CharacterMode,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_forms_agree_between_serde_and_from_str() {
        for &value in Progression::ALL {
            assert_eq!(value.as_str().parse(), Ok(value));
            assert_eq!(
                serde_json::to_value(value).ok(),
                Some(value.as_str().into())
            );
        }
        assert!("Ladder".parse::<Progression>().is_err());
    }
}
