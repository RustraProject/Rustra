//! Shared, observable application state.
use rustra_core::Phase;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

#[derive(Clone, Default)]
pub struct Context(Arc<AtomicU8>);

impl Context {
    pub fn phase(&self) -> Phase {
        match self.0.load(Ordering::Acquire) {
            0 => Phase::Starting,
            1 => Phase::Ready,
            2 => Phase::Stopping,
            _ => Phase::Stopped,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.phase() == Phase::Ready
    }
}

/// Single lifecycle writer. Only hand out read-only Context handles to consumers.
#[derive(Default)]
pub struct Lifecycle(Context);
impl Lifecycle {
    pub fn context(&self) -> Context {
        self.0.clone()
    }
    pub fn transition(&mut self, phase: Phase) {
        self.0.0.store(phase as u8, Ordering::Release);
    }
}
