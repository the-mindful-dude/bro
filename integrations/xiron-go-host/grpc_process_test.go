package xironhost

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"
	"syscall"

	v1 "github.com/xiron-runtime/xiron/shared/protocol/executor/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
)

// This test crosses the actual Xiron SDK gRPC boundary, starts the production
// worker executable, and lets that worker supervise a separate Rust process.
// It intentionally does not call Handler callbacks directly.

func TestNativeXironGRPCWorkerSIGTERMDrainsAndReapsRustHost(t *testing.T) {
	worker := os.Getenv("BRO_XIRON_TEST_WORKER_BIN")
	rustHost := os.Getenv("BRO_XIRON_TEST_HOST_BIN")
	if worker == "" || rustHost == "" { t.Skip("BRO_XIRON_TEST_WORKER_BIN and BRO_XIRON_TEST_HOST_BIN are set by CI") }
	dir := t.TempDir()
	grpcSocket := filepath.Join(dir, "xiron-worker.sock")
	readyFile := filepath.Join(dir, "xiron-worker.ready")
	if err := os.WriteFile(readyFile, []byte("stale-readiness"), 0o600); err != nil { t.Fatal(err) }
	rustSocket := filepath.Join(dir, "bro-rust.sock")
	cmd := exec.Command(worker)
	cmd.Env = append(os.Environ(),
		"XIRON_EXECUTOR_SOCKET="+grpcSocket, "XIRON_EXECUTOR_READY="+readyFile,
		"BRO_XIRON_RUST_HOST="+rustHost, "BRO_XIRON_RUST_ARGS="+mustJSONArgs(rustSocket), "BRO_XIRON_IPC_SOCKET="+rustSocket,
		"BRO_XIRON_STARTUP_TIMEOUT=10s", "BRO_XIRON_SHUTDOWN_TIMEOUT=8s",
		"BRO_XIRON_CANCELLATION=true", "BRO_XIRON_SUSPEND=true",
	)
	if err := cmd.Start(); err != nil { t.Fatalf("start production worker: %v", err) }
	processDone := make(chan struct{})
	var processErr error
	go func() { processErr = cmd.Wait(); close(processDone) }()
	defer func() { select { case <-processDone: default: _ = cmd.Process.Kill(); <-processDone } }()
	deadline := time.Now().Add(10*time.Second)
	for {
		if _,err:=os.Stat(readyFile);err==nil { break }
		select { case <-processDone: t.Fatalf("worker exited before readiness: %v",processErr); default: }
		if time.Now().After(deadline) { t.Fatal("worker did not publish readiness") }
		time.Sleep(10*time.Millisecond)
	}
	ctx,cancel:=context.WithTimeout(context.Background(),3*time.Second);defer cancel()
	conn,err:=grpc.DialContext(ctx,"unix://"+grpcSocket,
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithContextDialer(func(ctx context.Context,_ string)(net.Conn,error){return (&net.Dialer{}).DialContext(ctx,"unix",grpcSocket)}),
		grpc.WithBlock(),
	)
	if err!=nil { t.Fatalf("connect to worker: %v",err) }
	client:=v1.NewExecutorServiceClient(conn)
	if _,err:=client.Initialize(ctx,&v1.InitializeRequest{ProtocolVersion:ProtocolV1});err!=nil { _=conn.Close();t.Fatalf("initialize worker: %v",err) }
	if err:=cmd.Process.Signal(syscall.SIGTERM);err!=nil { _=conn.Close();t.Fatalf("send SIGTERM: %v",err) }
	select {
	case <-processDone:
		if processErr!=nil { _=conn.Close();t.Fatalf("worker exited after SIGTERM: %v",processErr) }
	case <-time.After(12*time.Second):
		_ = conn.Close()
		t.Fatal("worker did not complete graceful SIGTERM shutdown")
	}
	_ = conn.Close()
	if _,err:=os.Stat(rustSocket);!os.IsNotExist(err) { t.Fatalf("Rust IPC socket remains after worker shutdown: %v",err) }
}

func TestNativeXironGRPCWorkerLifecycle(t *testing.T) {
	worker := os.Getenv("BRO_XIRON_TEST_WORKER_BIN")
	rustHost := os.Getenv("BRO_XIRON_TEST_HOST_BIN")
	if worker == "" || rustHost == "" {
		t.Skip("BRO_XIRON_TEST_WORKER_BIN and BRO_XIRON_TEST_HOST_BIN are set by CI")
	}

	dir := t.TempDir()
	grpcSocket := filepath.Join(dir, "xiron-worker.sock")
	readyFile := filepath.Join(dir, "xiron-worker.ready")
	rustSocket := filepath.Join(dir, "bro-rust.sock")
	cmd := exec.Command(worker)
	cmd.Env = append(os.Environ(),
		"XIRON_EXECUTOR_SOCKET="+grpcSocket,
		"XIRON_EXECUTOR_READY="+readyFile,
		"BRO_XIRON_RUST_HOST="+rustHost,
		"BRO_XIRON_RUST_ARGS="+mustJSONArgs(rustSocket),
		"BRO_XIRON_IPC_SOCKET="+rustSocket,
		"BRO_XIRON_STARTUP_TIMEOUT=10s",
		"BRO_XIRON_MAX_CONCURRENT=4",
		"BRO_XIRON_CANCELLATION=true",
		"BRO_XIRON_SUSPEND=true",
	)
	if err := cmd.Start(); err != nil {
		t.Fatalf("start production worker: %v", err)
	}
	processDone := make(chan struct{})
	var processErr error
	go func() { processErr = cmd.Wait(); close(processDone) }()
	defer func() {
		select {
		case <-processDone:
		default:
			_ = cmd.Process.Kill()
			<-processDone
		}
	}()

	startupDeadline := time.Now().Add(10 * time.Second)
	for {
		if info, err := os.Stat(readyFile); err == nil {
			if info.Size() != 0 { t.Fatalf("worker reused stale readiness marker (size %d)", info.Size()) }
			break
		}
		select {
		case <-processDone:
			t.Fatalf("worker exited before readiness: %v", processErr)
		default:
		}
		if time.Now().After(startupDeadline) {
			t.Fatal("worker did not publish Xiron SDK readiness")
		}
		time.Sleep(10 * time.Millisecond)
	}

	dialCtx, cancelDial := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancelDial()
	conn, err := grpc.DialContext(dialCtx, "unix://"+grpcSocket,
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithContextDialer(func(ctx context.Context, _ string) (net.Conn, error) {
			return (&net.Dialer{}).DialContext(ctx, "unix", grpcSocket)
		}),
		grpc.WithBlock(),
	)
	if err != nil {
		t.Fatalf("connect to native Xiron gRPC socket: %v", err)
	}
	defer conn.Close()
	client := v1.NewExecutorServiceClient(conn)

	initCtx, cancelInit := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancelInit()
	initialized, err := client.Initialize(initCtx, &v1.InitializeRequest{
		ProtocolVersion: ProtocolV1,
		Metadata: map[string]string{"host": "bro-grpc-process-test"},
	})
	if err != nil {
		t.Fatalf("Xiron Initialize: %v", err)
	}
	if initialized.ProtocolVersion != ProtocolV1 {
		t.Fatalf("protocol version=%q", initialized.ProtocolVersion)
	}
	if !containsFeature(initialized.Features, FeatureCancellation) || !containsFeature(initialized.Features, FeatureSuspend) {
		t.Fatalf("expected negotiated cancellation and suspend, got %v", initialized.Features)
	}

	healthCtx, cancelHealth := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancelHealth()
	health, err := client.Health(healthCtx, &v1.HealthRequest{})
	if err != nil {
		t.Fatalf("Xiron Health: %v", err)
	}
	if !health.Ready {
		t.Fatalf("worker reported unhealthy: %s", health.Message)
	}

	operation := grpcCreateOperation()
	executeCtx, cancelExecute := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancelExecute()
	response, err := client.Execute(executeCtx, &v1.ExecuteRequest{
		ExecutionId: "grpc-execution-1", CorrelationId: "grpc-correlation-1",
		AttemptId: "grpc-attempt-1", LogicalOperationId: "grpc-logical-operation-1",
		Params: map[string]*v1.Value{"bro": grpcValue(map[string]any{
			"schema_version": 1, "action": "execute",
			"plan": map[string]any{"version": 1, "steps": []any{operation}},
		})},
	})
	if err != nil {
		t.Fatalf("Xiron Execute provider mutation: %v", err)
	}
	if response.Error != "" {
		t.Fatalf("provider mutation returned controlled error: %s", response.Error)
	}
	result := grpcValueToGo(response.Result["steps"])
	steps, ok := result.([]any)
	if !ok || len(steps) != 1 {
		t.Fatalf("unexpected execution steps: %#v", result)
	}
	step, ok := steps[0].(map[string]any)
	if !ok {
		t.Fatalf("unexpected execution step: %#v", steps[0])
	}
	outputs, ok := step["output"].([]any)
	if !ok || len(outputs) != 1 {
		t.Fatalf("unexpected provider output: %#v", step["output"])
	}
	created, ok := outputs[0].(map[string]any)
	if !ok || created["id"] != "records/grpc-e2e" || created["provider"] != "memory" {
		t.Fatalf("unexpected committed resource: %#v", outputs[0])
	}

	statusCtx, cancelStatus := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancelStatus()
	statusResponse, err := client.Execute(statusCtx, &v1.ExecuteRequest{
		ExecutionId: "grpc-execution-2", CorrelationId: "grpc-correlation-1",
		AttemptId: "grpc-attempt-2", LogicalOperationId: "grpc-logical-operation-1",
		Params: map[string]*v1.Value{"bro": grpcValue(map[string]any{
			"schema_version": 1, "action": "operation_status",
			"operation": operation, "step_index": 0,
		})},
	})
	if err != nil {
		t.Fatalf("Xiron Execute operation reconciliation: %v", err)
	}
	if statusResponse.Error != "" {
		t.Fatalf("operation status returned controlled error: %s", statusResponse.Error)
	}
	statusResult := grpcValueToGo(statusResponse.Result["status"])
	statusObject, ok := statusResult.(map[string]any)
	if !ok || statusObject["status"] != "committed" {
		t.Fatalf("expected committed idempotency status, got %#v", statusResult)
	}

	shutdownCtx, cancelShutdown := context.WithTimeout(context.Background(), 8*time.Second)
	defer cancelShutdown()
	if _, err := client.Shutdown(shutdownCtx, &v1.ShutdownRequest{TimeoutMs: 7000}); err != nil {
		t.Fatalf("Xiron Shutdown RPC: %v", err)
	}
	select {
	case <-processDone:
		if processErr != nil {
			t.Fatalf("worker/Rust supervised process exit: %v", processErr)
		}
	case <-time.After(8 * time.Second):
		t.Fatal("worker did not exit after graceful Xiron shutdown")
	}
}

func containsFeature(features []string, expected string) bool {
	for _, feature := range features {
		if feature == expected {
			return true
		}
	}
	return false
}

func grpcCreateOperation() map[string]any {
	return map[string]any{
		"provider": "memory",
		"request": map[string]any{
			"kind": "create", "inputs": []any{},
			"parameters": map[string]any{"resource": map[string]any{
				"id": "records/grpc-e2e", "kind": "record",
				"location": "memory://records/grpc-e2e",
				"attributes": map[string]any{},
			}},
			"payloads": []any{}, "idempotency_key": nil,
		},
	}
}

func grpcValue(value any) *v1.Value {
	switch item := value.(type) {
	case nil:
		return &v1.Value{Kind: &v1.Value_NullValue{NullValue: v1.NullValue_NULL_VALUE}}
	case bool:
		return &v1.Value{Kind: &v1.Value_BoolValue{BoolValue: item}}
	case string:
		return &v1.Value{Kind: &v1.Value_StringValue{StringValue: item}}
	case int:
		return &v1.Value{Kind: &v1.Value_NumberValue{NumberValue: float64(item)}}
	case int64:
		return &v1.Value{Kind: &v1.Value_NumberValue{NumberValue: float64(item)}}
	case float64:
		return &v1.Value{Kind: &v1.Value_NumberValue{NumberValue: item}}
	case []any:
		values := make([]*v1.Value, len(item))
		for i, child := range item { values[i] = grpcValue(child) }
		return &v1.Value{Kind: &v1.Value_ListValue{ListValue: &v1.ListValue{Values: values}}}
	case map[string]any:
		fields := make(map[string]*v1.Value, len(item))
		for key, child := range item { fields[key] = grpcValue(child) }
		return &v1.Value{Kind: &v1.Value_StructValue{StructValue: &v1.Struct{Fields: fields}}}
	default:
		panic(fmt.Sprintf("unsupported test value type %T", value))
	}
}

func grpcValueToGo(value *v1.Value) any {
	if value == nil { return nil }
	switch kind := value.Kind.(type) {
	case *v1.Value_NullValue:
		return nil
	case *v1.Value_BoolValue:
		return kind.BoolValue
	case *v1.Value_StringValue:
		return kind.StringValue
	case *v1.Value_NumberValue:
		return kind.NumberValue
	case *v1.Value_ListValue:
		items := make([]any, len(kind.ListValue.Values))
		for i, child := range kind.ListValue.Values { items[i] = grpcValueToGo(child) }
		return items
	case *v1.Value_StructValue:
		fields := make(map[string]any, len(kind.StructValue.Fields))
		for key, child := range kind.StructValue.Fields { fields[key] = grpcValueToGo(child) }
		return fields
	default:
		return nil
	}
}

func mustJSONArgs(socket string) string {
	encoded, err := json.Marshal([]string{socket})
	if err != nil { panic(err) }
	return string(encoded)
}
