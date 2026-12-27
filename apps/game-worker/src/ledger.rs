//! The Stone of Jordan count of one logical server, in the shape the engine reads: the newest
//! sale number with the number of Diablo Clone walks up to it, and that walk number for every
//! later sale a running game still has to look up.

use std::collections::BTreeMap;

use realm_internal_api::DCloneStatus;

#[derive(Default)]
pub(crate) struct Ledger(BTreeMap<u64, u64>);

impl Ledger {
    /// Entries are never changed once stored: games compare what they read earlier with what
    /// they read now. So a status that is not newer is ignored.
    pub(crate) fn observe(&mut self, status: DCloneStatus) {
        let (sales, walks) = self.head().unwrap_or_default();
        if status.total_sales > sales {
            self.0
                .insert(status.total_sales, status.activations.max(walks));
        }
    }

    pub(crate) fn head(&self) -> Option<(u64, u64)> {
        self.0
            .last_key_value()
            .map(|(&sales, &walks)| (sales, walks))
    }

    pub(crate) fn walks_at(&self, sale: u64) -> Option<u64> {
        let (newest, _) = self.head()?;
        if sale > newest {
            return None;
        }
        self.0.range(..=sale).next_back().map(|(_, &walks)| walks)
    }
}
