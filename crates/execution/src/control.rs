//! Cooperative execution cancellation, deadlines, and structured lifecycle events.
//!
//! Controls are host-owned and intentionally absent from serialized plans:
//! cancellation tokens and monotonic deadlines describe one execution attempt,
//! not the durable meaning of the plan.

use provider::OperationKind;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// Why an execution attempt stopped before completing its plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionStopReason {
    Cancelled,
    DeadlineExceeded,
}

/// A cloneable cooperative cancellation handle.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl CancellationToken {
    pub fn new() -> Self { Self::default() }

    /// Request cancellation. In-flight provider calls must cooperate separately.
    pub fn cancel(&self) { self.cancelled.store(true, Ordering::Release); }

    pub fn is_cancelled(&self) -> bool { self.cancelled.load(Ordering::Acquire) }
}

/// Lifecycle events emitted by an execution attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionEvent {
    PlanStarted { total_steps: usize },
    StepStarted { step_index: usize, total_steps: usize, provider: String, operation: OperationKind },
    StepCompleted { step_index: usize, total_steps: usize, provider: String, operation: OperationKind, elapsed: Duration },
    StepFailed { step_index: usize, total_steps: usize, provider: String, operation: OperationKind, elapsed: Duration, error: String },
    ExecutionStopped { completed_steps: usize, total_steps: usize, reason: ExecutionStopReason },
    PlanCompleted { total_steps: usize, elapsed: Duration },
}

/// Host-supplied observer for structured execution lifecycle events.
///
/// Implementations should be fast and non-blocking. Observer panics are not
/// caught; observers are trusted host code.
pub trait ExecutionEventSink: Send + Sync {
    fn on_event(&self, event: &ExecutionEvent);
}

/// Per-attempt controls. Clone this value to share cancellation with another
/// thread; deadlines use monotonic time and cannot be serialized.
#[derive(Clone, Default)]
pub struct ExecutionControl {
    cancellation: CancellationToken,
    deadline: Option<Instant>,
    event_sink: Option<Arc<dyn ExecutionEventSink>>,
}

impl std::fmt::Debug for ExecutionControl {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("ExecutionControl")
            .field("cancelled", &self.cancellation.is_cancelled())
            .field("has_deadline", &self.deadline.is_some())
            .field("has_event_sink", &self.event_sink.is_some())
            .finish()
    }
}

impl ExecutionControl {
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

    pub fn with_event_sink(mut self, sink: Arc<dyn ExecutionEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    pub fn cancellation_token(&self) -> CancellationToken { self.cancellation.clone() }

    pub fn stop_reason(&self) -> Option<ExecutionStopReason> {
        if self.cancellation.is_cancelled() {
            Some(ExecutionStopReason::Cancelled)
        } else if self.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            Some(ExecutionStopReason::DeadlineExceeded)
        } else {
            None
        }
    }

    pub(crate) fn check(&self) -> anyhow::Result<()> {
        match self.stop_reason() {
            Some(ExecutionStopReason::Cancelled) => anyhow::bail!("execution cancelled"),
            Some(ExecutionStopReason::DeadlineExceeded) => anyhow::bail!("execution deadline exceeded"),
            None => Ok(()),
        }
    }

    pub(crate) fn emit(&self, event: ExecutionEvent) {
        if let Some(sink) = &self.event_sink { sink.on_event(&event); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Mutex, thread};

    #[derive(Default)]
    struct Events(Mutex<Vec<ExecutionEvent>>);
    impl ExecutionEventSink for Events {
        fn on_event(&self, event: &ExecutionEvent) { self.0.lock().unwrap().push(event.clone()); }
    }

    #[test]
    fn cancellation_is_shared_between_cloned_tokens() {
        let token = CancellationToken::new();
        let other = token.clone();
        let thread = thread::spawn(move || other.cancel());
        thread.join().unwrap();
        assert!(token.is_cancelled());
        assert_eq!(ExecutionControl::new().with_cancellation(token).stop_reason(), Some(ExecutionStopReason::Cancelled));
    }

    #[test]
    fn deadline_is_monotonic_and_expires_without_a_timer_thread() {
        let control = ExecutionControl::new().with_deadline(Instant::now() - Duration::from_millis(1));
        assert_eq!(control.stop_reason(), Some(ExecutionStopReason::DeadlineExceeded));
        assert!(control.check().unwrap_err().to_string().contains("deadline exceeded"));
    }

    #[test]
    fn event_sink_receives_typed_events() {
        let events = Arc::new(Events::default());
        let control = ExecutionControl::new().with_event_sink(events.clone());
        control.emit(ExecutionEvent::PlanStarted { total_steps: 2 });
        assert_eq!(events.0.lock().unwrap().as_slice(), &[ExecutionEvent::PlanStarted { total_steps: 2 }]);
    }
}
