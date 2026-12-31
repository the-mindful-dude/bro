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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread, time::Duration};

    #[test]
    fn cancellation_token_is_shared_across_provider_control_clones() {
        let token = CancellationToken::new();
        let control = ProviderOperationControl::new().with_cancellation(token.clone());
        let worker_control = control.clone();
        let worker = thread::spawn(move || worker_control.cancellation_token().cancel());
        worker.join().unwrap();
        assert_eq!(control.stop_reason(), Some(ProviderStopReason::Cancelled));
        assert!(control.check().unwrap_err().to_string().contains("cancelled"));
    }

    #[test]
    fn deadline_is_visible_to_provider_and_expires_monotonically() {
        let control = ProviderOperationControl::new().with_timeout(Duration::from_millis(1));
        assert!(control.deadline().is_some());
        thread::sleep(Duration::from_millis(3));
        assert_eq!(control.stop_reason(), Some(ProviderStopReason::DeadlineExceeded));
        assert!(control.check().unwrap_err().to_string().contains("deadline exceeded"));
    }

    #[test]
    fn cancellation_takes_precedence_when_both_controls_are_stopped() {
        let token = CancellationToken::new();
        token.cancel();
        let control = ProviderOperationControl::new()
            .with_cancellation(token)
            .with_deadline(Instant::now() - Duration::from_secs(1));
        assert_eq!(control.stop_reason(), Some(ProviderStopReason::Cancelled));
    }
}
