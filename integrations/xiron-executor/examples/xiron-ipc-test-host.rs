//! Minimal executable host used by cross-language IPC integration tests.
//! Production hosts should construct their own provider/engine implementation.
use execution::ExecutionEngine;
use provider::{
    ExecutionPlan, ExecutionPlanPreview, ExecutionPlanStepPreview,
    ExecutionStepResult, PlannedOperation, ProviderOperationStatus,
};
use std::{
    env,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use xiron_executor::{
    host::XironHostRuntime, XironHostCapabilities,
};

struct TestHostEngine {
    executions: AtomicUsize,
}

impl ExecutionEngine for TestHostEngine {
    fn id(&self) -> &str { "xiron.ipc.integration-test" }

    fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
        plan.validate()?;
        Ok(ExecutionPlanPreview {
            version: plan.version,
            steps: plan.steps.iter().enumerate().map(|(step_index, step)| ExecutionPlanStepPreview {
                step_index,
                provider: step.provider.clone(),
                operation: step.request.kind,
                inputs: step.request.inputs.clone(),
                parameters: step.request.parameters.clone(),
                idempotency_key: step.request.idempotency_key.clone(),
            }).collect(),
        })
    }

    fn execute(&self, plan: &ExecutionPlan) -> anyhow::Result<Vec<ExecutionStepResult>> {
        plan.validate()?;
        self.executions.fetch_add(1, Ordering::SeqCst);
        Ok(plan.steps.iter().enumerate().map(|(step_index, step)| ExecutionStepResult {
            step_index,
            provider: step.provider.clone(),
            output: step.request.inputs.clone(),
            payloads: Vec::new(),
            metadata: Some(serde_json::json!({"idempotency_key": step.request.idempotency_key})),
        }).collect())
    }

    fn operation_status(&self, _: &PlannedOperation) -> anyhow::Result<ProviderOperationStatus> {
        Ok(ProviderOperationStatus::Unknown)
    }
}

fn main() -> anyhow::Result<()> {
    let socket_path = env::args().nth(1).ok_or_else(|| anyhow::anyhow!("socket path argument is required"))?;
    let runtime = XironHostRuntime::start(
        socket_path,
        Arc::new(TestHostEngine { executions: AtomicUsize::new(0) }),
        XironHostCapabilities {
            cancellation: true,
            suspend: true,
            max_concurrent_executions: 8,
        },
        Duration::from_secs(10),
    )?;
    runtime.wait()
}
