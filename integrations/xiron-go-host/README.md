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
