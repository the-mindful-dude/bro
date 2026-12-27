# Engineering and Architecture Rules

These rules apply to every change in this repository. They are requirements, not suggestions.

## Branch discipline

- Make all development changes directly on the existing dev branch.
- Do not create feature branches such as dev/foo, dev-work, or any other branch for implementation work.
- Never commit implementation work to main.
- Before writing, verify the current branch and current dev head. Use an expected-head/lease check when updating the branch so concurrent work is not overwritten.
- Keep commits focused and use descriptive messages.

## Production-grade engineering

- Treat every change as production work. Do not downgrade implementation quality because a feature is early or part of a first release.
- Do not substitute mock behavior, hard-coded outputs, fake compiler behavior, placeholder adapters, or empty scaffolding for requested implementation.
- Test doubles are permitted inside tests when they verify a real contract. They must not be presented as production backends.
- Do not claim a compiler, language, engine, plugin system, or integration works until a real implementation and relevant tests demonstrate it.
- Prefer explicit error handling, deterministic behavior, bounded inputs, safe defaults, and observable failure modes.
- Preserve existing CLI behavior and serialized contracts unless a deliberate migration is documented and tested.

## Crate and module boundaries

- The repository is a Cargo workspace. Do not add a root-level src/. Application source belongs under apps/; reusable logic belongs under crates/.
- Every independently owned architectural responsibility must live in its own crate. Do not create one catch-all crate for unrelated concerns.
- Every crate and application package must have its own README.md. It must document ownership, explicit non-goals, public contract, allowed dependencies, and verification commands.
- Keep dependencies acyclic and one-directional. A crate may consume another crate's documented public API; it must not reach into its source tree or depend on private implementation details.
- No circular dependencies, cross-crate relative source imports, hidden global registries shared between unrelated profiles, or convenience dependencies that bypass the public contract.
- Keep CLI parsing, terminal rendering, process exit codes, prompts, and presentation out of reusable language, IR, resource, provider, and compiler crates.
- Keep filesystem paths and filesystem safety policy inside filesystem-specific crates/adapters. Generic language and resource contracts must treat provider locations as opaque.
- Keep language frontends independent from compiler toolchains, artifact execution, provider registries, and runtime lifecycle.
- Keep compiler backends independent from execution engines. A compiler produces artifacts and diagnostics; it does not launch the result.
- Keep resource providers independent from execution policy. Providers implement declared resource operations; engines decide how plans are validated and executed.
- Keep the existing resource-plan execution engine distinct from any future engine for compiled programs or common IR.
- Keep Xiron-specific definitions, schemas, manifests, and runtime concepts outside Bro core. Integrate through a versioned adapter and public artifact contract.

## Contracts and compatibility

- Public types must have one authoritative owner. Do not duplicate resource, plan, diagnostic, or IR contract definitions across crates.
- Version serialized contracts and validate versions at boundaries. Never guess the meaning of an unknown version.
- Declare language identity, syntax version, semantic version, supported features, and interface versions explicitly as those contracts are introduced.
- Cross-language calls must declare a real boundary: serialization schema, ABI, or an explicitly guaranteed direct-call contract. Matching port names alone do not establish interoperability.
- Do not claim compiler/backend interchangeability without compatible semantic versions, required features, interface contracts, target support, and conformance evidence.
- Preserve source provenance through parsing, semantic analysis, IR lowering, diagnostics, and generated-artifact mapping.
- Treat backend-specific extensions as explicit, namespaced dependencies. They must not silently alter portable language semantics.
- Reject unsupported features and engine capabilities clearly. Never silently drop declarations that affect program meaning.

## Code organization

- Each crate should have a small public API and private implementation modules. Re-export only intentionally stable contracts.
- Keep one responsibility per module. Avoid giant files that combine parsing, validation, planning, execution, and presentation.
- Prefer explicit types over untyped maps where a contract is known. Use opaque JSON only for explicitly provider- or backend-owned extension data.
- Avoid catch-all utility modules and circular service layers.
- Do not add abstraction layers without a real boundary or consumer. Do not collapse existing architectural boundaries for convenience.
- Before adding a dependency, explain why the owning crate needs it and whether a standard-library or existing workspace solution is sufficient.
- Remove dead code and stale documentation when moving or replacing modules.

## Documentation requirements

- Update the relevant crate README, architecture documentation, and todos/TODO.md whenever ownership, public API, contracts, dependencies, or behavior changes.
- Update linked GitHub issues when implementation status, scope, dependencies, or acceptance criteria change.
- Architecture documentation belongs under docs/architecture/. Keep the root README as the concise project entry point.
- Architecture documentation must use headings, concise prose, lists, code examples, and diagrams. Do not add Markdown tables.
- Use animated SVGs to explain distinct concepts. Each SVG must illustrate one real architecture or contract, be stored under an appropriate assets directory, and be embedded from the relevant documentation. Do not reuse one decorative graphic to represent unrelated systems.
- Keep diagrams synchronized with implementation. Label planned capabilities as planned; do not draw them as implemented.
- Keep every README aligned with the visual and structural approach of the root README, including a relevant visual when the package has a distinct architecture worth illustrating.
- Prefer explicit links between overview documents and detailed design documents. Avoid duplicated specifications that can drift.

## Questions and decisions

- Ask the user when a requirement is materially ambiguous, conflicts with an existing contract, changes product direction, creates a security or compatibility trade-off, or requires a decision only the user can make.
- Do not guess at destructive behavior, public syntax, semantic meaning, compatibility policy, or project-specific integration requirements.
- When the decision is low-risk and already established by these rules or existing contracts, proceed with a documented engineering choice.
- Surface blockers and trade-offs clearly. Never hide uncertainty behind confident wording.

## Required completion checks

- Run formatting, workspace compilation, Clippy with warnings denied, unit tests, integration tests, and documentation tests when the environment permits.
- Add or update tests at the owning crate boundary. Verify cross-crate behavior through public APIs.
- Review dependency direction, public visibility, error propagation, serialization compatibility, and regression coverage before considering work complete.
- Verify that documentation, diagrams, TODOs, issues, and package READMEs match actual implementation.
- If a check cannot be run, state exactly which check and why. Do not imply it passed.
