//! Small, independent concurrency, timeout and failure policies.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::Instant,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid resilience limits")]
pub struct Invalid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("all admission slots are occupied")]
pub struct Full;

/// A single monotonic deadline covers admission, reading, attempts and backoff.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    total: Duration,
    attempt: Duration,
    backoff: Duration,
    attempts: u8,
}
impl Budget {
    pub fn new(
        total: Duration,
        attempt: Duration,
        attempts: u8,
        backoff: Duration,
    ) -> Result<Self, Invalid> {
        if total > Duration::from_secs(300)
            || attempt.is_zero()
            || attempt > total
            || !(1..=8).contains(&attempts)
            || backoff >= total
        {
            return Err(Invalid);
        }
        Ok(Self {
            total,
            attempt,
            attempts,
            backoff,
        })
    }
    pub fn total(self) -> Duration {
        self.total
    }
    pub fn attempt(self) -> Duration {
        self.attempt
    }
    pub fn attempts(self) -> u8 {
        self.attempts
    }
    pub fn start(self) -> Deadline {
        Deadline {
            policy: self,
            end: Instant::now() + self.total,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Deadline {
    policy: Budget,
    end: Instant,
}
impl Deadline {
    pub fn end(self) -> Instant {
        self.end
    }
    pub fn attempt_end(self) -> Instant {
        self.end.min(Instant::now() + self.policy.attempt)
    }
    /// Return the next wake-up only if time and attempts remain.
    pub fn retry_at(self, used: u8) -> Option<Instant> {
        if used == 0 || used >= self.policy.attempts {
            return None;
        }
        let when = Instant::now() + self.policy.backoff * (1u32 << (used - 1));
        (when < self.end).then_some(when)
    }
}

/// Reserve a finite admission slot synchronously before waiting for a worker.
#[derive(Clone)]
pub struct Bulkhead {
    slots: Arc<Semaphore>,
    workers: Arc<Semaphore>,
    active: usize,
    queue: usize,
}
pub struct Permit {
    _worker: OwnedSemaphorePermit,
    _slot: OwnedSemaphorePermit,
}
impl Bulkhead {
    pub fn new(active: usize, waiting: usize) -> Result<Self, Invalid> {
        if !(1..=65536).contains(&active) || waiting > 65536 {
            return Err(Invalid);
        }
        Ok(Self {
            slots: Arc::new(Semaphore::new(active + waiting)),
            workers: Arc::new(Semaphore::new(active)),
            active,
            queue: waiting,
        })
    }
    /// Dropping the future releases its queue slot even while waiting.
    pub async fn enter(&self) -> Result<Permit, Full> {
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| Full)?;
        let worker = self
            .workers
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Full)?;
        Ok(Permit {
            _worker: worker,
            _slot: slot,
        })
    }
    pub fn active(&self) -> usize {
        self.active - self.workers.available_permits()
    }
    pub fn waiting(&self) -> usize {
        (self.active + self.queue - self.slots.available_permits()).saturating_sub(self.active())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Closed,
    Open,
    HalfOpen,
}
struct Inner {
    generation: u64,
    failures: u32,
    reopen: Option<Instant>,
    testing: bool,
}
impl Inner {
    fn state(&self) -> State {
        match self.reopen {
            Some(until) if Instant::now() < until => State::Open,
            Some(_) => State::HalfOpen,
            None => State::Closed,
        }
    }
}
#[derive(Clone)]
pub struct Circuit {
    threshold: u32,
    cooldown: Duration,
    inner: Arc<Mutex<Inner>>,
}
impl Circuit {
    pub fn new(threshold: u32, cooldown: Duration) -> Result<Self, Invalid> {
        if threshold == 0 || cooldown.is_zero() || cooldown > Duration::from_secs(3600) {
            return Err(Invalid);
        }
        Ok(Self {
            threshold,
            cooldown,
            inner: Arc::new(Mutex::new(Inner {
                generation: 0,
                failures: 0,
                reopen: None,
                testing: false,
            })),
        })
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn state(&self) -> State {
        self.lock().state()
    }
    pub fn admit(&self) -> Option<Trial> {
        let mut inner = self.lock();
        match inner.state() {
            State::Open => return None,
            State::HalfOpen if inner.testing => return None,
            State::HalfOpen => inner.testing = true,
            State::Closed => {}
        }
        Some(Trial {
            circuit: self.clone(),
            generation: inner.generation,
            probe: inner.testing,
        })
    }
}

/// Generation fencing prevents late successes from closing a newer open circuit.
#[must_use]
pub struct Trial {
    circuit: Circuit,
    generation: u64,
    probe: bool,
}
impl Trial {
    pub fn finish(mut self, success: bool) {
        let mut inner = self.circuit.lock();
        if self.generation != inner.generation {
            return;
        }
        if success {
            inner.failures = 0;
            inner.reopen = None;
            if self.probe {
                inner.generation = inner.generation.wrapping_add(1);
            }
        } else {
            inner.failures = inner.failures.saturating_add(1);
            if self.probe || inner.failures >= self.circuit.threshold {
                inner.generation = inner.generation.wrapping_add(1);
                inner.reopen = Some(Instant::now() + self.circuit.cooldown);
            }
        }
        inner.testing = false;
        self.probe = false;
    }
}
impl Drop for Trial {
    fn drop(&mut self) {
        if self.probe {
            let mut inner = self.circuit.lock();
            if inner.generation == self.generation {
                inner.testing = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{advance, timeout};
    const SECOND: Duration = Duration::from_secs(1);

    #[tokio::test(start_paused = true)]
    async fn single_probe_survives_cancellation_and_stale_results() {
        let c = Circuit::new(2, SECOND).unwrap();
        let stale = c.admit().unwrap();
        c.admit().unwrap().finish(false);
        assert_eq!(c.state(), State::Closed);
        c.admit().unwrap().finish(false);
        stale.finish(true);
        assert_eq!(c.state(), State::Open);
        assert!(c.admit().is_none());
        advance(SECOND).await;
        assert_eq!(c.state(), State::HalfOpen);
        let probe = c.admit().unwrap();
        assert!(c.admit().is_none());
        drop(probe);
        c.admit().unwrap().finish(false);
        assert_eq!(c.state(), State::Open);
        advance(SECOND).await;
        c.admit().unwrap().finish(true);
        assert_eq!(c.state(), State::Closed);
    }
    #[tokio::test(start_paused = true)]
    async fn cancelled_waiters_release_their_slots() {
        let gate = Bulkhead::new(1, 1).unwrap();
        let held = gate.enter().await.unwrap();
        let other = gate.clone();
        let task = tokio::spawn(async move { other.enter().await });
        tokio::task::yield_now().await;
        assert_eq!((gate.active(), gate.waiting()), (1, 1));
        assert!(matches!(gate.enter().await, Err(Full)));
        task.abort();
        let _ = task.await;
        assert!(timeout(SECOND, gate.enter()).await.is_err());
        assert_eq!(gate.waiting(), 0);
        drop(held);
        assert_eq!(gate.active(), 0);
    }
    #[tokio::test(start_paused = true)]
    async fn never_extends_total_deadline() {
        let b = Budget::new(4 * SECOND, 2 * SECOND, 3, SECOND)
            .unwrap()
            .start();
        assert_eq!(b.attempt_end(), Instant::now() + 2 * SECOND);
        assert_eq!(b.retry_at(2), Some(Instant::now() + 2 * SECOND));
        assert_eq!(b.retry_at(3), None);
        advance(3 * SECOND).await;
        assert_eq!(b.attempt_end(), b.end());
        assert_eq!(b.retry_at(1), None);
        assert!(Budget::new(SECOND, SECOND, 9, Duration::ZERO).is_err());
    }
}
