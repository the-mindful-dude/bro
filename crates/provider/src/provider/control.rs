//! Provider-level cooperative cancellation and deadline contract.
//!
//! This contract lives below execution so every provider implementation can
//! observe per-attempt controls without depending on an execution engine.

use std::{
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

/// Cloneable cancellation signal shared by a host and provider operation.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl CancellationToken {
    pub fn new() -> Self { Self::default() }
    pub fn cancel(&self) { self.cancelled.store(true, Ordering::Release); }
    pub fn is_cancelled(&self) -> bool { self.cancelled.load(Ordering::Acquire) }
}

/// Controls visible to a provider while one operation is executing.
///
/// Providers should call check before expensive work and periodically during
/// blocking loops, retry delays, streaming, and network I/O. A provider must
/// not report success after observing a stop request.
#[derive(Debug, Clone, Default)]
pub struct ProviderOperationControl {
    cancellation: CancellationToken,
    deadline: Option<Instant>,
}

impl ProviderOperationControl {
    pub fn new() -> Self { Self::default() }
    pub fn with_cancellation(mut self, token: CancellationToken) -> Self {
        self.cancellation = token;
        self
    }
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.deadline = Some(Instant::now() + timeout);
        self
    }
    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = Some(deadline);
        self
    }
    pub fn cancellation_token(&self) -> CancellationToken { self.cancellation.clone() }
    pub fn is_cancelled(&self) -> bool { self.cancellation.is_cancelled() }
    pub fn deadline(&self) -> Option<Instant> { self.deadline }
    pub fn stop_reason(&self) -> Option<ProviderStopReason> {
        if self.is_cancelled() {
            Some(ProviderStopReason::Cancelled)
        } else if self.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            Some(ProviderStopReason::DeadlineExceeded)
        } else {
            None
        }
    }
    pub fn check(&self) -> anyhow::Result<()> {
        match self.stop_reason() {
            Some(ProviderStopReason::Cancelled) => anyhow::bail!("provider operation cancelled"),
            Some(ProviderStopReason::DeadlineExceeded) => anyhow::bail!("provider operation deadline exceeded"),
            None => Ok(()),
        }
    }
}

/// Provider-observable reason an operation should stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderStopReason {
    Cancelled,
    DeadlineExceeded,
}
