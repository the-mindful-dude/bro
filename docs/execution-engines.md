# Execution engines

Bro separates language processing from execution. A host can use Bro's parser and language service while supplying an entirely different execution engine.

## Responsibilities

- **Language frontend:** parses source, builds syntax/semantic structures, and eventually lowers programs into execution plans. It does not perform side effects.
- **Execution engine:** validates, schedules, and executes plans. A host may implement its own engine.
- **Resource provider:** an optional backend abstraction used by the built-in provider engine to operate on resources.
- **Host:** chooses an engine and controls its lifecycle, configuration, isolation, and observability.

A resource provider is not an execution engine. Implementing a custom engine does not require implementing `ResourceProvider`.

## Implement a host engine

Implement `bro::execution::ExecutionEngine`:

```rust
use bro::execution::ExecutionEngine;
use bro::provider::{
    ExecutionPlan, ExecutionPlanPreview, ExecutionPlanStepPreview,
    ExecutionStepResult,
};

struct HostEngine;

impl ExecutionEngine for HostEngine {
    fn id(&self) -> &str {
        "my-app.execution"
    }

    fn preview(&self, plan: &ExecutionPlan) -> anyhow::Result<ExecutionPlanPreview> {
        plan.validate()?;
        Ok(ExecutionPlanPreview {
            version: plan.version,
            steps: plan.steps.iter().enumerate().map(|(index, step)| {
                ExecutionPlanStepPreview {
                    step_index: index,
                    provider: step.provider.clone(),
                    operation: step.request.kind,
                    inputs: step.request.inputs.clone(),
                    parameters: step.request.parameters.clone(),
                }
            }).collect(),
        })
    }

    fn execute(
        &self,
        plan: &ExecutionPlan,
    ) -> anyhow::Result<Vec<ExecutionStepResult>> {
        self.preview(plan)?;
        // Interpret the plan using the host's own runtime or service.
        // Return one typed result for each successfully completed step.
        todo!("delegate to the host execution system")
    }
}
```

The preview method must be side-effect-free. The same engine instance can be supplied to the CLI application's initial command and every provider-backed pipeline stage. The execution method owns the host's execution policy, including isolation, scheduling, retries, cancellation, and observability. Those lifecycle contracts are being expanded; do not assume Bro currently provides them.

## Use the built-in provider engine

For applications that want Bro's provider registry, use `ProviderExecutionEngine`:

```rust
use bro::execution::{ExecutionEngine, ProviderExecutionEngine};
use bro::provider::{ProviderRegistry, ResourceProvider};
use std::sync::Arc;

let mut engine = ProviderExecutionEngine::new(ProviderRegistry::new());
engine.register_provider(Arc::new(my_provider))?;
let preview = engine.preview(&plan)?;
let results = engine.execute(&plan)?;
# Ok::<(), anyhow::Error>(())
```

This engine is optional. It delegates each planned operation to a registered `ResourceProvider`. A host may instead implement `ExecutionEngine` directly.

## Design constraints

- Do not put filesystem paths, terminal UI, Clap types, or process-global state in the engine interface.
- Do not make the language service instantiate or select an engine.
- Keep provider-specific parameters and locator interpretation inside the selected backend.
- Preserve resource identity, provider ownership, opaque payloads, and structured metadata in execution results.
- Use trait-based Rust host injection for now. Dynamic library loading and a third-party binary plugin ABI are explicitly out of scope.
- Engine lifecycle contracts for cancellation, progress, typed failures, and version negotiation are tracked in [issue #7](https://github.com/the-mindful-dude/bro/issues/7).
