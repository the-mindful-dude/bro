# Xiron Go host bridge

This is a separate Go module implementing the native Xiron Go SDK executor.Handler boundary for Bro. It adds no Go dependency to Bro core or the Rust workspace.

## Boundary

Handler.SDKHandler returns native SDK callbacks. The Xiron SDK owns gRPC serving, Unix socket setup, readiness signaling, and process lifecycle. The handler maps the full ExecutionRequest into a transport-neutral Bro request, preserving execution, correlation, attempt, and logical-operation IDs, timeout, resume delivery ID, signal name, and payload.

Bridge is the replaceable connection to Bro's Rust adapter. A production implementation can use cgo, local IPC, or another host transport. It receives the original request-scoped Go context, so cancellation is forwarded without polling or detached goroutines. The implementation must honor that context when cancellation is negotiated.

## Capabilities and lifecycle

Cancellation and suspend are advertised only when both the Bro bridge reports support and the host enables the corresponding capability. Suspend responses are validated and converted to the SDK ExecutionResult.Suspend shape. Resume payloads are copied before crossing the bridge boundary.

Initialize is required before Execute. Health checks readiness and delegates to the bridge. Shutdown stops admission, waits for in-flight calls using the SDK-provided shutdown context, and then closes the bridge.

## Dependency pin

Both Xiron Go submodules are pinned to the same immutable upstream commit. The shared module requirement in this main module supersedes the SDK's placeholder shared version through normal Go module version selection; no unpublished local replace path is relied upon.

## Test

    go mod tidy
    go test -race ./...
    go vet ./...


The bridge clones nested map/slice request values before dispatch so a backend cannot mutate SDK-owned request maps through shared references. Repeated identical initialization returns the original negotiated features and metadata.


## Concrete Rust transport

SocketBridge is the concrete Unix-domain-socket implementation of Bridge. Configure it with the socket path exported by XironIpcServer. Enable cancellation on the SocketBridge only when the Rust session was configured to advertise cancellation, and set the matching Handler capability. The transport uses one connection per request and a matching cancel control frame on active execute connections.


## Cross-language process verification

CI builds the Rust `xiron-ipc-test-host` example and starts it as a separate process from the Go test suite. The Go integration test uses `NewUnixHandler` against its real Unix socket, negotiates both features, checks health, submits a mutating Bro plan, verifies the Rust result and delivery-aware idempotency key, then exercises the SDK shutdown callback and waits for the Rust process to exit. The example engine is test-only; production hosts inject their own engine/provider registry.
