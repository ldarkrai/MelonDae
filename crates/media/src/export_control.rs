use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use crate::Error;

#[derive(Clone, Default)]
pub struct ExportControl(Arc<State>);

#[derive(Default)]
struct State {
    commit: Mutex<()>,
    cancelled: AtomicBool,
    progress: AtomicU64,
}

impl ExportControl {
    pub fn cancel(&self) {
        if let Ok(_guard) = self.0.commit.lock() {
            self.0.cancelled.store(true, Ordering::Release);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    pub fn check(&self) -> Result<(), Error> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    pub fn progress(&self) -> (u32, u32) {
        let pair = self.0.progress.load(Ordering::Relaxed);
        (pair as u32, (pair >> 32) as u32)
    }

    pub(crate) fn reset(&self, total: u32) {
        self.0
            .progress
            .store(u64::from(total) << 32, Ordering::Relaxed);
    }

    pub(crate) fn step(&self) {
        self.0.progress.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn publish<T>(&self, commit: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let _guard = self.0.commit.lock().map_err(|_| Error::Cancelled)?;
        self.check()?;
        commit()
    }
}
