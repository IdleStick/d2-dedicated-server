//! The rules for an account name, which the realm and the admin import share.

/// The client's edit box.
const MAX_LEN: usize = 15;
/// Realm policy, as is the set of characters: the client's own rules are unknown.
const MIN_LEN: usize = 2;
const PUNCTUATION: &str = "-_.[]";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AccountNameError {
    #[error("an account name has at least {MIN_LEN} characters")]
    TooShort,
    #[error("an account name has at most {MAX_LEN} characters")]
    TooLong,
    #[error("an account name has letters, digits and {PUNCTUATION:?} only")]
    Characters,
}

pub fn validate_account_name(name: &str) -> Result<(), AccountNameError> {
    if name.len() < MIN_LEN {
        return Err(AccountNameError::TooShort);
    }
    if name.len() > MAX_LEN {
        return Err(AccountNameError::TooLong);
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || PUNCTUATION.contains(c))
    {
        return Err(AccountNameError::Characters);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_realm_character_set() {
        assert_eq!(validate_account_name("Bud.[x]_-9"), Ok(()));
        assert_eq!(validate_account_name("ab"), Ok(()));
        assert_eq!(validate_account_name(&"a".repeat(MAX_LEN)), Ok(()));
    }

    #[test]
    fn refuses_what_the_realm_refuses() {
        assert_eq!(validate_account_name("a"), Err(AccountNameError::TooShort));
        assert_eq!(
            validate_account_name(&"a".repeat(MAX_LEN + 1)),
            Err(AccountNameError::TooLong)
        );
        assert_eq!(
            validate_account_name("bad name"),
            Err(AccountNameError::Characters)
        );
        assert_eq!(
            validate_account_name("na\u{ef}ve"),
            Err(AccountNameError::Characters)
        );
    }
}
