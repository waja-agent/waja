//! One scheduler per turn. All descendants compete for the same slots and task budget.
use std::cell::Cell;
use tokio::sync::{Semaphore, SemaphorePermit};
use waja_util::{Cancel, Error, Result};

pub struct Swarm {
    slots: Semaphore,
    limit: Cell<usize>,
    depth: usize,
    left: Cell<usize>,
    stop: Cancel,
}

impl Swarm {
    pub fn new(agents: usize, depth: usize, budget: usize, stop: Cancel) -> Result<Self> {
        if !(1..=32).contains(&agents) || !(1..=5).contains(&depth) || !(1..=128).contains(&budget) {
            return Err(Error::Runtime("Invalid swarm limits".into()));
        }
        Ok(Self {
            slots: Semaphore::new(agents),
            limit: Cell::new(agents),
            depth,
            left: Cell::new(budget),
            stop,
        })
    }

    pub fn remaining(&self) -> usize {
        self.left.get()
    }

    pub fn limit(&self) -> usize {
        self.limit.get()
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    pub fn stop(&self) -> &Cancel {
        &self.stop
    }

    /// Charge on admission. A parked worker resumes without spending a second assignment.
    pub async fn admit(&self, depth: usize) -> Result<Slot<'_>> {
        if !(1..=self.depth).contains(&depth) {
            return Err(Error::Runtime("Delegation depth exceeded".into()));
        }
        let permit = self.acquire().await?;
        let left = self
            .remaining()
            .checked_sub(1)
            .ok_or_else(|| Error::Runtime("Delegation budget exhausted".into()))?;
        self.left.set(left);
        Ok(Slot {
            pool: self,
            permit: Some(permit),
        })
    }

    async fn acquire(&self) -> Result<SemaphorePermit<'_>> {
        tokio::select! {
            biased;
            () = self.stop.cancelled() => Err(Error::Interrupted {partial:None}),
            slot = self.slots.acquire() => Ok(slot.expect("pool never closed")),
        }
    }
}

pub struct Slot<'a> {
    pool: &'a Swarm,
    permit: Option<SemaphorePermit<'a>>,
}

impl Slot<'_> {
    /// Release capacity before waiting for children, even in a single-worker swarm.
    pub fn park(&mut self) {
        self.permit.take();
    }

    pub async fn resume(&mut self) -> Result<()> {
        if self.permit.is_none() {
            self.permit = Some(self.pool.acquire().await?);
        }
        Ok(())
    }

    /// Retire a slot after a provider or resource limit. Always leave capacity to drain.
    pub fn throttle(mut self) {
        let limit = self.pool.limit();
        if limit > 1
            && let Some(permit) = self.permit.take()
        {
            permit.forget();
            self.pool.limit.set(limit - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::future::join_all;

    #[tokio::test]
    async fn bounded_and_cancellable() {
        for limit in [1, 4, 17, 32] {
            let stop = Cancel::new();
            let pool = Swarm::new(limit, 5, 64, stop.clone()).unwrap();
            let now = Cell::new(0);
            let peak = Cell::new(0);
            let jobs = (0..64).map(|_| async {
                let _slot = pool.admit(1).await.unwrap();
                now.set(now.get() + 1);
                peak.set(peak.get().max(now.get()));
                tokio::task::yield_now().await;
                now.set(now.get() - 1);
            });
            join_all(jobs).await;
            assert_eq!(peak.get(), limit);
            assert!(pool.admit(2).await.is_err());
            stop.cancel();
            assert!(matches!(pool.admit(1).await, Err(Error::Interrupted { .. })));
        }
    }

    #[tokio::test]
    async fn parked_slots_share_budget_and_resume_at_reduced_capacity() {
        let pool = Swarm::new(2, 3, 3, Cancel::new()).unwrap();
        pool.admit(1).await.unwrap().throttle();
        let mut parent = pool.admit(1).await.unwrap();
        parent.park();
        pool.admit(2).await.unwrap().throttle();
        parent.resume().await.unwrap();
        assert_eq!(pool.limit(), 1);
        assert_eq!(pool.remaining(), 0);
        assert!(pool.admit(4).await.is_err());
        pool.stop().cancel();
        assert!(pool.admit(3).await.is_err());
    }
}
