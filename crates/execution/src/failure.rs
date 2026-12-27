//! Stable, machine-readable failures for host execution orchestration.

use serde::{Deserialize, Serialize};
use std::{error::Error, fmt};

/// Stable failure categories exposed independently of provider error strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionFailureKind {
    Cancelled,
    DeadlineExceeded,
    PlanRejected,
    ProviderExecution,
    ProviderOutputRejected,
    EngineExecution,
}

/// Guidance for safely deciding whether an operation may be attempted again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryDisposition {
    /// Do not retry without changing the request or receiving new authorization.
    Never,
    /// The operation is known not to have committed; retry with backoff is safe.
    AfterBackoff,
    /// The commit state may be uncertain; reconcile provider state before retrying.
    ReconcileBeforeRetry,
}

/// Structured execution failure.
///
/// The type is wrapped in anyhow for compatibility with existing APIs. Hosts
/// can downcast the error or serialize this value for workflow/recovery logic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionFailure {
    pub kind: ExecutionFailureKind,
    pub retry: RetryDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    pub completed_steps: usize,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
}

impl ExecutionFailure {
    pub fn new(
        kind: ExecutionFailureKind,
        retry: RetryDisposition,
        step_index: Option<usize>,
        provider: Option<String>,
        completed_steps: usize,
        message: impl Into<String>,
        cause: Option<String>,
    ) -> Self {
        Self { kind, retry, step_index, provider, completed_steps, message: message.into(), cause }
    }

    pub fn into_anyhow(self) -> anyhow::Error { anyhow::Error::new(self) }
}

impl fmt::Display for ExecutionFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?}: {}", self.kind, self.message)?;
        if let Some(provider) = &self.provider { write!(formatter, " (provider: {provider})")?; }
        if let Some(step) = self.step_index { write!(formatter, " (step: {})", step + 1)?; }
        if let Some(cause) = &self.cause { write!(formatter, ": {cause}")?; }
        Ok(())
    }
}

impl Error for ExecutionFailure {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_round_trips_as_machine_readable_json() {
        let failure = ExecutionFailure::new(
            ExecutionFailureKind::ProviderExecution,
            RetryDisposition::ReconcileBeforeRetry,
            Some(2),
            Some("remote-store".into()),
            2,
            "provider operation failed",
            Some("connection closed after request submission".into()),
        );
        let encoded = serde_json::to_string(&failure).unwrap();
        let decoded: ExecutionFailure = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, failure);
    }

    #[test]
    fn failure_is_downcastable_through_anyhow() {
        let error = ExecutionFailure::new(
            ExecutionFailureKind::Cancelled,
            RetryDisposition::Never,
            Some(0),
            Some("memory".into()),
            0,
            "execution cancelled",
            None,
        ).into_anyhow();
        let failure = error.downcast_ref::<ExecutionFailure>().unwrap();
        assert_eq!(failure.kind, ExecutionFailureKind::Cancelled);
        assert_eq!(failure.retry, RetryDisposition::Never);
    }
}
