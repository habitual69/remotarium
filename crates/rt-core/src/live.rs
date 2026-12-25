//! A result that grows while rclone works on it.
use std::{
    future::Future,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::{sync::watch, task::AbortHandle};

/// Stops the work when dropped.
pub struct Live<T> {
    data: Arc<Shared<T>>,
    task: AbortHandle,
}

pub(crate) struct Shared<T> {
    value: Mutex<T>,
    changed: watch::Sender<u64>,
}

impl<T> Shared<T> {
    pub fn update(&self, change: impl FnOnce(&mut T)) {
        change(&mut self.value.lock().unwrap_or_else(PoisonError::into_inner));
        self.changed.send_modify(|n| *n += 1);
    }
}

impl<T: Send + 'static> Live<T> {
    /// Must run inside tokio.
    pub(crate) fn start<F>(value: T, work: impl FnOnce(Arc<Shared<T>>) -> F) -> Self
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let data = Arc::new(Shared {
            value: Mutex::new(value),
            changed: watch::Sender::new(0),
        });
        let task = tokio::spawn(work(data.clone())).abort_handle();
        Self { data, task }
    }
    pub fn get(&self) -> MutexGuard<'_, T> {
        self.data
            .value
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.data.changed.subscribe()
    }
    pub fn is_running(&self) -> bool {
        !self.task.is_finished()
    }
}

impl<T> Drop for Live<T> {
    fn drop(&mut self) {
        self.task.abort();
    }
}
