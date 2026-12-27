//! What a CD key block can be held to. The client proves a key with a hash over its private value,
//! which only Blizzard can check, so a well-made invented key passes.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use realm_bnet::bncs::{AuthCheckResult, CdKey, PRODUCT_D2XP};
use realm_credentials::CredentialKey;
use realm_persistence::CdKeyDigest;

/// Names what the digests are of, apart from other uses of the key file.
const DIGEST_LABEL: &str = "cd-key";
/// Length and product value of the keys of each game, from
/// <https://bnetdocs.org/document/20>: Diablo II, then Lord of Destruction.
const REAL_KEYS: [&[(u32, u32)]; 2] = [
    &[(16, 0x06), (16, 0x07), (26, 0x18)],
    &[(16, 0x0a), (16, 0x0c), (26, 0x19)],
];

/// Which of the client's two keys is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Classic,
    Expansion,
}

/// The order of the key blocks.
const SLOTS: [Slot; 2] = [Slot::Classic, Slot::Expansion];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    /// No key, or nothing that could be one.
    Invalid(Slot),
    WrongProduct(Slot),
    Banned(Slot),
    InUse(Slot),
}

impl Refused {
    pub(crate) fn result(self) -> AuthCheckResult {
        use AuthCheckResult as Code;
        let (slot, classic, expansion) = match self {
            Self::Invalid(slot) => (slot, Code::InvalidKey, Code::InvalidExpansionKey),
            Self::WrongProduct(slot) => (slot, Code::WrongProduct, Code::WrongExpansionProduct),
            Self::Banned(slot) => (slot, Code::KeyDisabled, Code::ExpansionKeyDisabled),
            Self::InUse(slot) => (slot, Code::KeyInUse, Code::ExpansionKeyInUse),
        };
        match slot {
            Slot::Classic => classic,
            Slot::Expansion => expansion,
        }
    }
}

/// Why the blocks cannot be those of the keys a client of `product` owns. One key sent twice is
/// caught here too: no product value is good for both games.
pub(crate) fn implausible(product: u32, keys: &[CdKey]) -> Option<Refused> {
    let owned = if product == PRODUCT_D2XP { 2 } else { 1 };
    if keys.len() > owned {
        return Some(Refused::Invalid(Slot::Classic));
    }
    for (index, (slot, real)) in SLOTS.into_iter().zip(REAL_KEYS).take(owned).enumerate() {
        let Some(key) = keys.get(index) else {
            return Some(Refused::Invalid(slot));
        };
        if !real.iter().any(|&(length, _)| length == key.length) {
            return Some(Refused::Invalid(slot));
        }
        if !real.contains(&(key.length, key.product)) {
            return Some(Refused::WrongProduct(slot));
        }
    }
    None
}

/// The digests of the keys that were sent, each with the slot it came in. A block of length zero
/// holds no key.
pub(crate) fn digests(secret: &CredentialKey, keys: &[CdKey]) -> (Vec<Slot>, Vec<CdKeyDigest>) {
    SLOTS
        .into_iter()
        .zip(keys)
        .filter(|(_, key)| key.length != 0)
        .map(|(slot, key)| {
            let identity = [key.product.to_le_bytes(), key.public.to_le_bytes()].concat();
            (slot, CdKeyDigest(secret.digest(DIGEST_LABEL, &identity)))
        })
        .unzip()
}

/// The keys of the connections there are, so it is bounded by their limit.
#[derive(Default)]
pub(crate) struct KeysInUse(Mutex<HashSet<CdKeyDigest>>);

impl KeysInUse {
    fn lock(&self) -> MutexGuard<'_, HashSet<CdKeyDigest>> {
        // No code runs under the lock that could leave the set half changed.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes all of `keys`, which differ from each other, or none: then the position of one that
    /// is taken.
    pub(crate) fn claim(&self, keys: &[CdKeyDigest]) -> Result<Claim<'_>, usize> {
        let mut held = self.lock();
        if let Some(position) = keys.iter().position(|key| held.contains(key)) {
            return Err(position);
        }
        held.extend(keys);
        Ok(Claim {
            held: self,
            keys: keys.to_vec(),
        })
    }
}

/// Frees its keys when dropped.
pub(crate) struct Claim<'a> {
    held: &'a KeysInUse,
    keys: Vec<CdKeyDigest>,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        let mut held = self.held.lock();
        for key in &self.keys {
            held.remove(key);
        }
    }
}
