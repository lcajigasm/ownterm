mod message;

pub use message::Message;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Memory reserved for one input until the PTY finishes writing or drops it.
pub struct InputPermit {
    pub(crate) used: Arc<AtomicUsize>,
    pub(crate) charge: usize,
    pub(crate) interrupt_guard: Option<Box<dyn Fn() -> bool + Send + Sync>>,
}

impl Drop for InputPermit {
    fn drop(&mut self) {
        self.used.fetch_sub(self.charge, Ordering::Relaxed);
    }
}
