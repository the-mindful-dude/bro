# Engineering and Architecture Rules

These rules apply to every change in this repository.

## Branch discipline

1. Make all development changes directly on the existing `dev` branch.
2. Do not create feature branches, including branches named `dev/...`.
3. Never commit implementation work to `main`.
4. Before writing, verify the current branch and current `dev` head. Use an expected head check when updating the branch so concurrent work is not overwritten.
5. Keep commits focused and use descriptive messages.

## Production quality

1. Treat every change as production work, including early features and the first release.
2. Do not substitute mock behavior, hard coded outputs, fake compiler behavior, placeholder adapters, or empty scaffolding for real implementation.
3. Test doubles are permitted in tests when they verify a real contract. They must not be presented as production implementations.
4. Do not claim a compiler, language, engine, plugin system, or integration works until a real implementation and relevant tests demonstrate it.
5. Prefer explicit error handling, deterministic behavior, bounded inputs, safe defaults, and observable failure modes.
6. Preserve existing CLI behavior and serialized contracts unless a deliberate migration is documented and tested.

## Package and module boundaries

1. The repository is a Cargo workspace. Application source belongs under `apps/`; reusable logic belongs under `crates/`. Do not add a root level `src/`.
2. Each independently owned architectural responsibility belongs in its own package. Do not create catch all packages for unrelated concerns.
3. Every crate and application package must have a README describing ownership, explicit non goals, public contracts, allowed dependencies, and verification commands.
4. Keep dependencies acyclic and directional. A package may consume another package's documented public API, but must not reach into its source tree or private implementation.
5. Do not introduce circular dependencies, cross package relative source imports, hidden global registries shared between unrelated profiles, or dependencies that bypass public contracts.
6. Keep CLI parsing, terminal rendering, process exit codes, prompts, and presentation out of reusable language, IR, resource, provider, and compiler packages.
7. Keep filesystem paths and filesystem safety policy inside filesystem specific packages or adapters. Generic language and resource contracts treat provider locations as opaque.
8. Keep language frontends independent from compiler toolchains, artifact execution, provider registries, and runtime lifecycle.
9. Keep compiler backends independent from execution engines. A compiler produces artifacts and diagnostics. It does not launch the result.
10. Keep resource providers independent from execution policy. Providers implement declared resource operations. Engines decide how plans are validated and executed.
11. Keep the resource plan execution engine distinct from any future engine for compiled programs or common IR.
12. Keep Xiron definitions, schemas, manifests, and runtime concepts outside Bro core. Integrate through a versioned adapter and public artifact contract.
13. Treat compiler engines as independently installable providers behind BCEP. Providers may be implemented in any language that conforms to the published binding; do not require a shared native Rust ABI.
14. Compiler providers consume verified Bro ProgramIR and return artifacts/diagnostics. They must not redefine language semantics, execute artifacts, or silently drop unsupported IR features.
15. The shipped default compiler is an ordinary BCEP provider. It must use the same descriptor, capability preflight, compile request/response, artifact validation, and conformance contract as third-party providers; never create a privileged built-in path.
16. Cross-language providers implement the normative protocol binding, not a Rust trait or unstable native ABI. In-process Rust traits are adapters only and must preserve BCEP logical semantics.
17. Select providers outside .bro source through explicit project/build/CLI/host configuration. Use the ordinary package graph and bro.lock; do not add a second plugin manifest or provider lockfile.
18. Validate provider identity/version, BCEP version, Bro semantic edition, IR/dialect versions, required attributes, target, ABI, and artifact/runtime contracts before compilation.
19. Keep compiler-provider replacement separate from ProgramEngine/runtime replacement. A compatible artifact/runtime pairing must be checked explicitly.

## Contracts and compatibility

1. Public types have one authoritative owner. Do not duplicate resource, plan, diagnostic, or IR definitions across packages.
2. Version serialized contracts and validate versions at boundaries. Never guess the meaning of an unknown version.
3. Declare language identity, syntax version, semantic version, supported features, and interface versions explicitly as those contracts are introduced.
4. Cross language calls must declare a real boundary through a serialization schema, ABI, or explicitly guaranteed direct call contract. Matching port names do not establish interoperability.
5. Do not claim compiler or backend interchangeability without compatible semantic versions, required features, interface contracts, target support, and conformance evidence.
6. Preserve source provenance through parsing, semantic analysis, IR lowering, diagnostics, and generated artifact mapping.
7. Treat backend specific extensions as explicit, namespaced dependencies. They must not silently alter portable language semantics.
8. Reject unsupported features and engine capabilities clearly. Never silently drop declarations that affect program meaning.

## Code organization

1. Each package should have a small public API and private implementation modules. Re export only intentionally stable contracts.
2. Keep one responsibility per module. Avoid giant files that combine parsing, validation, planning, execution, and presentation.
3. Prefer explicit types over untyped maps where a contract is known. Use opaque JSON only for explicitly provider or backend owned extension data.
4. Avoid catch all utility modules and circular service layers.
5. Do not add abstraction layers without a real boundary or consumer. Do not collapse existing architectural boundaries for convenience.
6. Before adding a dependency, explain why the owning package needs it and whether a standard library or existing workspace solution is sufficient.
7. Remove dead code and stale documentation when moving or replacing modules.

## Documentation

Treat [docs/VISION.md](docs/VISION.md) as the aspirational project north star and read it before making language- or platform-direction changes. Use [BCEP](docs/architecture/compiler-engine-protocol.md) for compiler-provider work, [the language specification](docs/language-specification.md) for source semantics, [common IR](docs/architecture/common-ir.md) for ProgramIR, and [language portability](docs/architecture/language-portability.md) for replacement guarantees.

1. Update the relevant package README, architecture documentation, and `todos/TODO.md` whenever ownership, public API, contracts, dependencies, or behavior changes.
2. Update linked GitHub issues when implementation status, scope, dependencies, or acceptance criteria change.
3. Keep the root README focused on the project purpose, motivation, aims, and practical entry points. Detailed architecture belongs under `docs/architecture/`.
4. Use diagrams only when they materially improve understanding. Do not add decorative visuals, animations, or link flows.
5. Keep diagrams synchronized with implementation. Label planned capabilities as planned and never depict them as implemented.
6. Avoid Markdown tables. Use headings, concise prose, lists, and code examples.
7. Avoid duplicated specifications that can drift. Link to the authoritative document when further detail is needed.

## Questions and decisions

1. Ask the user when a requirement is materially ambiguous, conflicts with an existing contract, changes product direction, creates a security or compatibility trade off, or requires a decision only the user can make.
2. Do not guess at destructive behavior, public syntax, semantic meaning, compatibility policy, or project specific integration requirements.
3. When a decision is low risk and already established by these rules or existing contracts, proceed with a documented engineering choice.
4. Surface blockers and trade offs clearly. Never hide uncertainty behind confident wording.

## Completion checks

1. Run formatting, workspace compilation, Clippy with warnings denied, unit tests, integration tests, and documentation tests when the environment permits.
2. Add or update tests at the owning package boundary. Verify cross package behavior through public APIs.
3. Review dependency direction, public visibility, error propagation, serialization compatibility, and regression coverage before considering work complete.
4. Verify that documentation, TODOs, issues, and package READMEs match actual implementation.
5. If a check cannot be run, state exactly which check and why. Do not imply it passed.
