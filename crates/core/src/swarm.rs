//! A turn owns one pool. Both initial assignments and subsequent delegations share its
//! FIFO admission limit and the kernel's stop signal. No job is detached from its caller.
use std::{cell::Cell, future::Future};
use tokio::sync::Semaphore;
use waja_util::{Cancel, Error, Result};

pub struct Swarm {
    slots: Semaphore,
    left: Cell<usize>,
    stop: Cancel,
}

impl Swarm {
    pub fn new(parallel: bool, stop: Cancel) -> Self {
        Self {
            slots: Semaphore::new(if parallel { 4 } else { 1 }),
            left: Cell::new(16),
            stop,
        }
    }

    /// The job receives cancellation so it can reap its subprocess before releasing its slot.
    pub async fn run<T, F: Future<Output = Result<T>>>(&self, job: impl FnOnce(Cancel) -> F) -> Result<T> {
        let _permit = tokio::select! {
            biased;
            () = self.stop.cancelled() => return Err(Error::Interrupted {partial:None}),
            slot = self.slots.acquire() => slot.expect("pool never closed"),
        };
        let left = self
            .left
            .get()
            .checked_sub(1)
            .ok_or_else(|| Error::Runtime("Delegation budget exhausted".into()))?;
        self.left.set(left);
        job(self.stop.clone()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::future::join_all;

    #[tokio::test]
    async fn bounded_and_cancellable() {
        for parallel in [true, false] {
            let stop = Cancel::new();
            let pool = Swarm::new(parallel, stop.clone());
            let now = Cell::new(0);
            let peak = Cell::new(0);
            let jobs = (0..8).map(|i| {
                let (now, peak) = (&now, &peak);
                pool.run(move |_| async move {
                    now.set(now.get() + 1);
                    peak.set(peak.get().max(now.get()));
                    tokio::task::yield_now().await;
                    now.set(now.get() - 1);
                    Ok(i)
                })
            });
            assert_eq!(
                join_all(jobs).await.into_iter().collect::<Result<Vec<_>>>().unwrap(),
                (0..8).collect::<Vec<_>>()
            );
            assert_eq!(peak.get(), if parallel { 4 } else { 1 });
            stop.cancel();
            assert!(matches!(
                pool.run(|_| async { Ok(()) }).await,
                Err(Error::Interrupted { .. })
            ));
        }
    }
}
