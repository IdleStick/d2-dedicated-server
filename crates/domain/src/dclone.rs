//! Per-GSID DClone progression.
//!
//! UNVERIFIED: stock 1.14d contains no activation trigger; it was Battle.net server behaviour.
//! Hence [`ActivationRule`] has no production implementation here.

use std::future::Future;

use serde::{Deserialize, Serialize};

use crate::{EventId, EventPayload, GameEvent, Gsid};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DCloneProgress {
    pub gsid: Gsid,
    pub sales_since_activation: u64,
    pub total_sales: u64,
    pub activations: u64,
}

impl DCloneProgress {
    pub fn new(gsid: Gsid) -> Self {
        Self {
            gsid,
            sales_since_activation: 0,
            total_sales: 0,
            activations: 0,
        }
    }
}

pub trait ActivationRule: Send + Sync {
    /// Called with the progress that already includes the sale being recorded.
    fn should_activate(&self, progress: &DCloneProgress) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DCloneActivation {
    pub gsid: Gsid,
    pub activation_number: u64,
    pub trigger_event_id: EventId,
}

/// Storage steps of [`record_soj_sale`]. The implementor must make all calls on one value atomic:
/// either every effect is committed or none is.
pub trait DCloneTransaction {
    type Error;

    /// Records the event as processed. Returns `false` if it already was.
    fn claim_event(
        &mut self,
        event: &GameEvent,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;

    /// Loads the progress and locks it until the transaction ends.
    fn load_progress(
        &mut self,
        gsid: Gsid,
    ) -> impl Future<Output = Result<DCloneProgress, Self::Error>> + Send;

    fn store_progress(
        &mut self,
        progress: &DCloneProgress,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    fn enqueue_activation(
        &mut self,
        activation: &DCloneActivation,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaleOutcome {
    Duplicate,
    Counted(DCloneProgress),
    Activated(DCloneActivation, DCloneProgress),
}

pub async fn record_soj_sale<T: DCloneTransaction>(
    tx: &mut T,
    event: &GameEvent,
    rule: &dyn ActivationRule,
) -> Result<SaleOutcome, T::Error> {
    // Exhaustive on purpose: a new event type must not be counted as a sale by accident.
    match event.payload {
        EventPayload::SojSold {} => {}
    }
    if !tx.claim_event(event).await? {
        return Ok(SaleOutcome::Duplicate);
    }
    let mut progress = tx.load_progress(event.gsid).await?;
    progress.sales_since_activation += 1;
    progress.total_sales += 1;

    if !rule.should_activate(&progress) {
        tx.store_progress(&progress).await?;
        return Ok(SaleOutcome::Counted(progress));
    }

    progress.sales_since_activation = 0;
    progress.activations += 1;
    let activation = DCloneActivation {
        gsid: event.gsid,
        activation_number: progress.activations,
        trigger_event_id: event.event_id,
    };
    tx.enqueue_activation(&activation).await?;
    tx.store_progress(&progress).await?;
    Ok(SaleOutcome::Activated(activation, progress))
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{HashMap, HashSet},
        convert::Infallible,
    };

    use time::OffsetDateTime;

    use super::*;
    use crate::{GameId, PayloadVersion, WorkerId};

    #[derive(Default)]
    struct MemoryTransaction {
        claimed: HashSet<EventId>,
        progress: HashMap<Gsid, DCloneProgress>,
        activations: Vec<DCloneActivation>,
    }

    impl DCloneTransaction for MemoryTransaction {
        type Error = Infallible;

        async fn claim_event(&mut self, event: &GameEvent) -> Result<bool, Infallible> {
            Ok(self.claimed.insert(event.event_id))
        }

        async fn load_progress(&mut self, gsid: Gsid) -> Result<DCloneProgress, Infallible> {
            Ok(*self
                .progress
                .entry(gsid)
                .or_insert_with(|| DCloneProgress::new(gsid)))
        }

        async fn store_progress(&mut self, progress: &DCloneProgress) -> Result<(), Infallible> {
            self.progress.insert(progress.gsid, *progress);
            Ok(())
        }

        async fn enqueue_activation(
            &mut self,
            activation: &DCloneActivation,
        ) -> Result<(), Infallible> {
            self.activations.push(*activation);
            Ok(())
        }
    }

    /// Arbitrary test value; says nothing about the real trigger.
    struct EverySecondSale;

    impl ActivationRule for EverySecondSale {
        fn should_activate(&self, progress: &DCloneProgress) -> bool {
            progress.sales_since_activation == 2
        }
    }

    fn gsid(value: i64) -> Gsid {
        Gsid::new(value).unwrap()
    }

    fn sale(gsid: Gsid) -> GameEvent {
        GameEvent {
            event_id: EventId::new(),
            occurred_at: OffsetDateTime::UNIX_EPOCH,
            gsid,
            game_id: GameId::new(),
            worker_id: WorkerId::new(),
            payload_version: PayloadVersion::CURRENT,
            payload: EventPayload::SojSold {},
        }
    }

    async fn record(tx: &mut MemoryTransaction, event: &GameEvent) -> SaleOutcome {
        record_soj_sale(tx, event, &EverySecondSale).await.unwrap()
    }

    #[tokio::test]
    async fn gsids_progress_independently() {
        let mut tx = MemoryTransaction::default();
        record(&mut tx, &sale(gsid(1))).await;
        let other = record(&mut tx, &sale(gsid(2))).await;
        assert!(matches!(other, SaleOutcome::Counted(p) if p.total_sales == 1));
        assert_eq!(tx.progress[&gsid(1)].total_sales, 1);
        assert!(tx.activations.is_empty());
    }

    #[tokio::test]
    async fn duplicate_event_is_not_counted() {
        let mut tx = MemoryTransaction::default();
        let event = sale(gsid(1));
        record(&mut tx, &event).await;
        assert_eq!(record(&mut tx, &event).await, SaleOutcome::Duplicate);
        assert_eq!(tx.progress[&gsid(1)].total_sales, 1);
    }

    #[tokio::test]
    async fn activation_resets_the_cycle_and_enqueues_once() {
        let mut tx = MemoryTransaction::default();
        record(&mut tx, &sale(gsid(1))).await;
        let trigger = sale(gsid(1));
        let expected_activation = DCloneActivation {
            gsid: gsid(1),
            activation_number: 1,
            trigger_event_id: trigger.event_id,
        };
        let expected_progress = DCloneProgress {
            gsid: gsid(1),
            sales_since_activation: 0,
            total_sales: 2,
            activations: 1,
        };
        assert_eq!(
            record(&mut tx, &trigger).await,
            SaleOutcome::Activated(expected_activation, expected_progress)
        );

        assert_eq!(record(&mut tx, &trigger).await, SaleOutcome::Duplicate);
        assert_eq!(tx.activations, [expected_activation]);
        assert_eq!(tx.progress[&gsid(1)], expected_progress);
    }
}
