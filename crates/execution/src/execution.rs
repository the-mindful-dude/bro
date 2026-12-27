//! Replaceable execution-engine boundary.
//!
//! Language frontends produce provider-neutral execution plans. Hosts choose an
//! engine that interprets those plans; the language service does not construct,
//! own, or invoke an engine. The built-in provider engine is one implementation,
//! not a requirement for embedding applications.

use crate::{ExecutionControl, ExecutionEvent, ExecutionFailure, ExecutionFailureKind, ExecutionStopReason, RetryDisposition};
use crate::provider::{
    ExecutionPlan, ExecutionPlanPreview, ExecutionStepResult, PlannedOperation,
    ProviderOperationStatus, ProviderRegistry,
};
use std::{sync::Arc, time::Instant};

/// Executes a validated, serializable plan.
///
/// Implementations may use Bro's provider registry, an embedded runtime, a
/// remote execution service, a sandbox, or a host application's own machinery.
/// The trait deliberately exposes plans and results rather than CLI types,
/// filesystem paths, process state, or language-parser internals.
pub trait ExecutionEngine: Send + Sync {
    /// Stable engine identifier chosen by the host.
    fn id(&self) -> &str;

    /// Validate and describe a plan without performing side effects.
    fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview>;

    /// Execute a plan and return one result for each completed plan step.
    fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>>;

    /// Reconcile the provider's recorded state for an idempotent operation.
    /// This is a read-only query: it never retries or replays the operation.
    /// Custom engines may implement an equivalent host-specific lookup.
    fn operation_status(
        &self,
        _operation: &PlannedOperation,
    ) -> anyhow::Result<ProviderOperationStatus> {
        Ok(ProviderOperationStatus::Unsupported)
    }

    /// Execute with cooperative cancellation, a monotonic deadline, and
    /// structured lifecycle events. Existing custom engines remain compatible:
    /// the default checks controls before and after their execute call. Engines
    /// that can stop between steps should override this method.
    fn execute_with_control(
        &self,
        plan: &ExecutionPlan,
        control: &ExecutionControl,
    ) -> anyhow::Result<Vec<ExecutionStepResult>> {
        let started = Instant::now();
        control.check()?;
        self.preview(plan)?;
        control.emit(ExecutionEvent::PlanStarted { total_steps: plan.steps.len() });
        let result = self.execute(plan);
        match result {
            Ok(results) => {
                if let Some(reason) = control.stop_reason() {
                    control.emit(ExecutionEvent::ExecutionStopped {
                        completed_steps: results.len(), total_steps: plan.steps.len(), reason,
                    });
                    anyhow::bail!("execution stopped after engine completion: {reason:?}");
                }
                control.emit(ExecutionEvent::PlanCompleted { total_steps: plan.steps.len(), elapsed: started.elapsed() });
                Ok(results)
            }
            Err(error) => Err(error),
        }
    }
}

/// Default engine that delegates plan steps to registered resource providers.
///
/// Hosts are free to replace this implementation with their own
/// `ExecutionEngine`; providers are an implementation detail of this engine,
/// not a mandatory dependency of the language layer.
#[derive(Clone, Default)]
pub struct ProviderExecutionEngine {
    providers: ProviderRegistry,
}

impl ProviderExecutionEngine {
    pub fn new(providers: ProviderRegistry) -> Self {
        Self { providers }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn register_provider(
        &mut self,
        provider: Arc<dyn crate::provider::ResourceProvider>,
    ) -> anyhow::Result<()> {
        self.providers.register(provider)
    }

    pub fn providers(&self) -> &ProviderRegistry {
        &self.providers
    }
}

fn stop_failure(
    reason: ExecutionStopReason,
    step_index: Option<usize>,
    provider: Option<String>,
    completed_steps: usize,
    cause: Option<String>,
) -> ExecutionFailure {
    let (kind, message) = match reason {
        ExecutionStopReason::Cancelled => (ExecutionFailureKind::Cancelled, "execution was cancelled"),
        ExecutionStopReason::DeadlineExceeded => (ExecutionFailureKind::DeadlineExceeded, "execution deadline was exceeded"),
    };
    ExecutionFailure::new(
        kind,
        RetryDisposition::Never,
        step_index,
        provider,
        completed_steps,
        message,
        cause,
    )
}

impl ExecutionEngine for ProviderExecutionEngine {
    fn id(&self) -> &str {
        "bro.provider-engine"
    }

    fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
        self.providers.preview(plan)
    }

    fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
        self.providers.execute(plan)
    }

    fn operation_status(
        &self,
        operation: &PlannedOperation,
    ) -> anyhow::Result<ProviderOperationStatus> {
        self.providers.operation_status(operation)
    }

    fn execute_with_control(
        &self,
        plan: &ExecutionPlan,
        control: &ExecutionControl,
    ) -> anyhow::Result<Vec<ExecutionStepResult>> {
        let started = Instant::now();
        control.check().map_err(|error| stop_failure(
            control.stop_reason().expect("failed control check has a stop reason"),
            None, None, 0, Some(format!("{error:#}")),
        ).into_anyhow())?;
        // Preserve the all-steps-before-side-effects guarantee.
        self.preview(plan).map_err(|error| ExecutionFailure::new(
            ExecutionFailureKind::PlanRejected,
            RetryDisposition::Never,
            None,
            None,
            0,
            "execution plan failed preflight",
            Some(format!("{error:#}")),
        ).into_anyhow())?;
        let total_steps = plan.steps.len();
        control.emit(ExecutionEvent::PlanStarted { total_steps });
        let mut results = Vec::with_capacity(total_steps);

        for (index, step) in plan.steps.iter().enumerate() {
            if let Some(reason) = control.stop_reason() {
                control.emit(ExecutionEvent::ExecutionStopped {
                    completed_steps: results.len(), total_steps, reason,
                });
                return Err(stop_failure(
                    reason, Some(index), plan.steps.get(index).map(|step| step.provider.clone()),
                    results.len(), None,
                ).into_anyhow());
            }
            let step_started = Instant::now();
            control.emit(ExecutionEvent::StepStarted {
                step_index: index, total_steps, provider: step.provider.clone(),
                operation: step.request.kind,
            });
            match self.providers.execute_step_with_control(step, index, control.provider_control()) {
                Ok(result) => {
                    control.emit(ExecutionEvent::StepCompleted {
                        step_index: index, total_steps, provider: step.provider.clone(),
                        operation: step.request.kind, elapsed: step_started.elapsed(),
                    });
                    results.push(result);
                }
                Err(error) => {
                    control.emit(ExecutionEvent::StepFailed {
                        step_index: index, total_steps, provider: step.provider.clone(),
                        operation: step.request.kind, elapsed: step_started.elapsed(),
                        error: format!("{error:#}"),
                    });
                    if let Some(reason) = control.stop_reason() {
                        control.emit(ExecutionEvent::ExecutionStopped {
                            completed_steps: results.len(), total_steps, reason,
                        });
                        return Err(stop_failure(
                            reason, Some(index), Some(step.provider.clone()), results.len(),
                            Some(format!("{error:#}")),
                        ).into_anyhow());
                    }
                    return Err(ExecutionFailure::new(
                        ExecutionFailureKind::ProviderExecution,
                        RetryDisposition::ReconcileBeforeRetry,
                        Some(index),
                        Some(step.provider.clone()),
                        results.len(),
                        format!("provider '{}' failed execution plan step {}", step.provider, index + 1),
                        Some(format!("{error:#}")),
                    ).into_anyhow());
                }
            }
        }

        if let Some(reason) = control.stop_reason() {
            control.emit(ExecutionEvent::ExecutionStopped {
                completed_steps: results.len(), total_steps, reason,
            });
            return Err(stop_failure(reason, None, None, results.len(), None).into_anyhow());
        }
        control.emit(ExecutionEvent::PlanCompleted { total_steps, elapsed: started.elapsed() });
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{
        OperationKind, OperationRequest, PlannedOperation, ProviderCapabilities,
        ProviderExecutionOutput, ResourceProvider,
    };
    use crate::resource::ResourceDescriptor;

    struct EchoProvider;

    impl ResourceProvider for EchoProvider {
        fn id(&self) -> &str { "echo" }

        fn capabilities(&self) -> ProviderCapabilities {
            ProviderCapabilities::new([OperationKind::Discover])
        }

        fn execute(&self, operation: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
            Ok(operation.request.inputs.clone())
        }

        fn execute_with_data(&self, operation: &PlannedOperation) -> anyhow::Result<ProviderExecutionOutput> {
            Ok(ProviderExecutionOutput::resources(operation.request.inputs.clone()))
        }
    }

    #[test]
    fn provider_engine_delegates_preview_and_execution_to_registered_providers() -> anyhow::Result<()> {
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(Arc::new(EchoProvider))?;
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation {
            provider: "echo".into(),
            request: OperationRequest::new(OperationKind::Discover),
        });

        let preview = engine.preview(&plan)?;
        assert_eq!(preview.steps.len(), 1);
        assert_eq!(preview.steps[0].provider, "echo");
        let result = engine.execute(&plan)?;
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].provider, "echo");
        assert!(result[0].output.is_empty());
        Ok(())
    }

    #[test]
    fn provider_engine_cancels_between_steps_and_reports_partial_progress() -> anyhow::Result<()> {
        use crate::{CancellationToken, ExecutionEvent, ExecutionEventSink, ExecutionStopReason};
        use std::sync::{Mutex, atomic::{AtomicUsize, Ordering}};

        struct CancellingProvider { token: CancellationToken, calls: AtomicUsize }
        impl ResourceProvider for CancellingProvider {
            fn id(&self) -> &str { "cancel-provider" }
            fn capabilities(&self) -> ProviderCapabilities {
                ProviderCapabilities::new([OperationKind::Discover])
            }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                self.token.cancel();
                Ok(Vec::new())
            }
        }
        #[derive(Default)]
        struct Events(Mutex<Vec<ExecutionEvent>>);
        impl ExecutionEventSink for Events {
            fn on_event(&self, event: &ExecutionEvent) { self.0.lock().unwrap().push(event.clone()); }
        }

        let token = CancellationToken::new();
        let provider = Arc::new(CancellingProvider { token: token.clone(), calls: AtomicUsize::new(0) });
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(provider.clone())?;
        let mut plan = ExecutionPlan::new();
        for _ in 0..2 {
            plan.push(PlannedOperation {
                provider: "cancel-provider".into(),
                request: OperationRequest::new(OperationKind::Discover),
            });
        }
        let events = Arc::new(Events::default());
        let control = ExecutionControl::new()
            .with_cancellation(token)
            .with_event_sink(events.clone());
        let error = engine.execute_with_control(&plan, &control).unwrap_err();
        assert!(error.to_string().contains("Cancelled"));
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        let captured = events.0.lock().unwrap();
        assert!(matches!(captured.last(), Some(ExecutionEvent::ExecutionStopped {
            completed_steps: 1, total_steps: 2, reason: ExecutionStopReason::Cancelled
        })));
        Ok(())
    }

    #[test]
    fn provider_engine_deadline_prevents_all_provider_side_effects() -> anyhow::Result<()> {
        use std::time::{Duration, Instant};
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct CountingProvider(AtomicUsize);
        impl ResourceProvider for CountingProvider {
            fn id(&self) -> &str { "deadline-provider" }
            fn capabilities(&self) -> ProviderCapabilities { ProviderCapabilities::new([OperationKind::Discover]) }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(Vec::new())
            }
        }
        let provider = Arc::new(CountingProvider(AtomicUsize::new(0)));
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(provider.clone())?;
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "deadline-provider".into(), request: OperationRequest::new(OperationKind::Discover) });
        let control = ExecutionControl::new().with_deadline(Instant::now() - Duration::from_millis(1));
        assert!(engine.execute_with_control(&plan, &control).unwrap_err().to_string().contains("deadline exceeded"));
        assert_eq!(provider.0.load(Ordering::SeqCst), 0);
        Ok(())
    }

    #[test]
    fn provider_engine_emits_failure_event_for_the_failing_step() -> anyhow::Result<()> {
        use crate::{ExecutionEvent, ExecutionEventSink};
        use std::sync::Mutex;
        struct FailingProvider;
        impl ResourceProvider for FailingProvider {
            fn id(&self) -> &str { "failing" }
            fn capabilities(&self) -> ProviderCapabilities { ProviderCapabilities::new([OperationKind::Discover]) }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
                anyhow::bail!("injected provider failure")
            }
        }
        #[derive(Default)]
        struct Events(Mutex<Vec<ExecutionEvent>>);
        impl ExecutionEventSink for Events {
            fn on_event(&self, event: &ExecutionEvent) { self.0.lock().unwrap().push(event.clone()); }
        }
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(Arc::new(FailingProvider))?;
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "failing".into(), request: OperationRequest::new(OperationKind::Discover) });
        let events = Arc::new(Events::default());
        let control = ExecutionControl::new().with_event_sink(events.clone());
        let error = engine.execute_with_control(&plan, &control).unwrap_err();
        let failure = error.downcast_ref::<ExecutionFailure>().unwrap();
        assert_eq!(failure.kind, ExecutionFailureKind::ProviderExecution);
        assert_eq!(failure.retry, RetryDisposition::ReconcileBeforeRetry);
        assert_eq!(failure.step_index, Some(0));
        assert_eq!(failure.provider.as_deref(), Some("failing"));
        assert_eq!(failure.completed_steps, 0);
        let captured = events.0.lock().unwrap();
        assert!(matches!(captured.last(), Some(ExecutionEvent::StepFailed {
            step_index: 0, provider, operation: OperationKind::Discover, error, ..
        }) if provider == "failing" && error.contains("injected provider failure")));
        Ok(())
    }
    #[test]
    fn provider_can_observe_cancellation_during_a_long_running_operation() -> anyhow::Result<()> {
        use crate::{CancellationToken, ExecutionEvent, ExecutionEventSink, ExecutionStopReason};
        use std::{sync::{Mutex, atomic::{AtomicBool, Ordering}}, thread, time::Duration};

        struct CooperativeProvider { observed: Arc<AtomicBool> }
        impl ResourceProvider for CooperativeProvider {
            fn id(&self) -> &str { "cooperative" }
            fn capabilities(&self) -> ProviderCapabilities { ProviderCapabilities::new([OperationKind::Discover]) }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> { Ok(Vec::new()) }
            fn execute_with_control(
                &self,
                _: &PlannedOperation,
                control: &provider::ProviderOperationControl,
            ) -> anyhow::Result<ProviderExecutionOutput> {
                loop {
                    if control.check().is_err() {
                        self.observed.store(true, Ordering::SeqCst);
                        control.check()?;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
        #[derive(Default)]
        struct Events(Mutex<Vec<ExecutionEvent>>);
        impl ExecutionEventSink for Events {
            fn on_event(&self, event: &ExecutionEvent) { self.0.lock().unwrap().push(event.clone()); }
        }

        let token = CancellationToken::new();
        let canceller = token.clone();
        let observed = Arc::new(AtomicBool::new(false));
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(Arc::new(CooperativeProvider { observed: observed.clone() }))?;
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "cooperative".into(), request: OperationRequest::new(OperationKind::Discover) });
        let events = Arc::new(Events::default());
        let control = ExecutionControl::new().with_cancellation(token).with_event_sink(events.clone());
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(15));
            canceller.cancel();
        });
        let result = engine.execute_with_control(&plan, &control);
        thread.join().unwrap();
        let error = result.unwrap_err();
        assert!(format!("{error:#}").contains("cancelled"));
        let failure = error.downcast_ref::<ExecutionFailure>().unwrap();
        assert_eq!(failure.kind, ExecutionFailureKind::Cancelled);
        assert_eq!(failure.retry, RetryDisposition::Never);
        assert_eq!(failure.completed_steps, 0);
        assert!(observed.load(Ordering::SeqCst));
        assert!(matches!(events.0.lock().unwrap().last(), Some(ExecutionEvent::ExecutionStopped {
            completed_steps: 0, total_steps: 1, reason: ExecutionStopReason::Cancelled
        })));
        Ok(())
    }

    #[test]
    fn provider_can_observe_deadline_during_a_long_running_operation() -> anyhow::Result<()> {
        use std::time::{Duration, Instant};
        struct DeadlineProvider;
        impl ResourceProvider for DeadlineProvider {
            fn id(&self) -> &str { "deadline-aware" }
            fn capabilities(&self) -> ProviderCapabilities { ProviderCapabilities::new([OperationKind::Discover]) }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> { Ok(Vec::new()) }
            fn execute_with_control(
                &self,
                _: &PlannedOperation,
                control: &provider::ProviderOperationControl,
            ) -> anyhow::Result<ProviderExecutionOutput> {
                loop {
                    control.check()?;
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(Arc::new(DeadlineProvider))?;
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "deadline-aware".into(), request: OperationRequest::new(OperationKind::Discover) });
        let control = ExecutionControl::new().with_deadline(Instant::now() + Duration::from_millis(10));
        let error = engine.execute_with_control(&plan, &control).unwrap_err();
        assert!(format!("{error:#}").contains("deadline exceeded"));
        let failure = error.downcast_ref::<ExecutionFailure>().unwrap();
        assert_eq!(failure.kind, ExecutionFailureKind::DeadlineExceeded);
        assert_eq!(failure.retry, RetryDisposition::Never);
        Ok(())
    }

    #[test]
    fn preflight_rejection_is_typed_and_guaranteed_not_retryable() -> anyhow::Result<()> {
        struct CountingProvider(Arc<std::sync::atomic::AtomicUsize>);
        impl ResourceProvider for CountingProvider {
            fn id(&self) -> &str { "read-only" }
            fn capabilities(&self) -> ProviderCapabilities { ProviderCapabilities::new([OperationKind::Read]) }
            fn execute(&self, _: &PlannedOperation) -> anyhow::Result<Vec<ResourceDescriptor>> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(Vec::new())
            }
        }
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(Arc::new(CountingProvider(calls.clone())))?;
        let mut plan = ExecutionPlan::new();
        plan.push(PlannedOperation { provider: "read-only".into(), request: OperationRequest::new(OperationKind::Delete) });
        let error = engine.execute_with_control(&plan, &ExecutionControl::new()).unwrap_err();
        let failure = error.downcast_ref::<ExecutionFailure>().unwrap();
        assert_eq!(failure.kind, ExecutionFailureKind::PlanRejected);
        assert_eq!(failure.retry, RetryDisposition::Never);
        assert_eq!(failure.completed_steps, 0);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        Ok(())
    }


    #[test]
    fn execution_engine_exposes_provider_status_without_replaying_operation() -> anyhow::Result<()> {
        use crate::provider::{OperationKind, OperationRequest, PlannedOperation, ProviderOperationStatus};
        use resource::ResourceDescriptor;
        let provider = Arc::new(crate::provider::memory::MemoryProvider::new());
        let mut engine = ProviderExecutionEngine::empty();
        engine.register_provider(provider.clone())?;
        let resource = ResourceDescriptor::new("durable/status", "record", Some("memory://durable/status"))?;
        let operation = PlannedOperation {
            provider: "memory".into(),
            request: OperationRequest::new(OperationKind::Create)
                .with_parameter("resource", serde_json::to_value(&resource)?)
                .with_idempotency_key("durable-status-key"),
        };
        assert_eq!(engine.operation_status(&operation)?, ProviderOperationStatus::Unknown);
        let mut plan = ExecutionPlan::new();
        plan.push(operation.clone());
        let result = engine.execute(&plan)?.remove(0);
        assert_eq!(engine.operation_status(&operation)?, ProviderOperationStatus::Committed(
            crate::provider::ProviderExecutionOutput::resources(result.output)
        ));
        assert_eq!(provider.len()?, 1);
        Ok(())
    }


}
