//! Replaceable execution-engine boundary.
//!
//! Language frontends produce provider-neutral execution plans. Hosts choose an
//! engine that interprets those plans; the language service does not construct,
//! own, or invoke an engine. The built-in provider engine is one implementation,
//! not a requirement for embedding applications.

use crate::{ExecutionControl, ExecutionEvent, ExecutionStopReason};
use crate::provider::{
    ExecutionPlan, ExecutionPlanPreview, ExecutionStepResult, ProviderRegistry,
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

    fn execute_with_control(
        &self,
        plan: &ExecutionPlan,
        control: &ExecutionControl,
    ) -> anyhow::Result<Vec<ExecutionStepResult>> {
        let started = Instant::now();
        control.check()?;
        // Preserve the all-steps-before-side-effects guarantee.
        self.preview(plan)?;
        let total_steps = plan.steps.len();
        control.emit(ExecutionEvent::PlanStarted { total_steps });
        let mut results = Vec::with_capacity(total_steps);

        for (index, step) in plan.steps.iter().enumerate() {
            if let Some(reason) = control.stop_reason() {
                control.emit(ExecutionEvent::ExecutionStopped {
                    completed_steps: results.len(), total_steps, reason,
                });
                anyhow::bail!("execution stopped before step {}: {reason:?}", index + 1);
            }
            let step_started = Instant::now();
            control.emit(ExecutionEvent::StepStarted {
                step_index: index, total_steps, provider: step.provider.clone(),
                operation: step.request.kind,
            });
            let mut single = ExecutionPlan::new();
            single.push(step.clone());
            match self.providers.execute(&single) {
                Ok(mut step_results) => {
                    anyhow::ensure!(step_results.len() == 1,
                        "provider engine returned an unexpected result count for step {}", index + 1);
                    let mut result = step_results.pop().expect("result count was checked");
                    result.step_index = index;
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
                    return Err(error.context(format!("execution plan stopped at step {}", index + 1)));
                }
            }
        }

        if let Some(reason) = control.stop_reason() {
            control.emit(ExecutionEvent::ExecutionStopped {
                completed_steps: results.len(), total_steps, reason,
            });
            anyhow::bail!("execution stopped after step completion: {reason:?}");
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
}
