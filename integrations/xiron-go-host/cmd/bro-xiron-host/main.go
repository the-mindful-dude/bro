package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"os/signal"
	"strconv"
	"strings"
	"syscall"
	"time"

	executor "github.com/xiron-runtime/xiron/packages/executor-sdks/golang"
	xironhost "github.com/the-mindful-dude/bro/integrations/xiron-go-host"
	v1 "github.com/xiron-runtime/xiron/shared/protocol/executor/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
)

type configuration struct {
	rustBinary     string
	rustArgs       []string
	ipcSocket      string
	grpcSocket     string
	readyFile      string
	startupTimeout time.Duration
	shutdownTimeout time.Duration
	maxConcurrent  int
	eventBuffer int
	capabilities   xironhost.Capabilities
}

func loadConfiguration(getenv func(string) string) (configuration, error) {
	cfg := configuration{
		rustBinary: strings.TrimSpace(getenv("BRO_XIRON_RUST_HOST")),
		ipcSocket: strings.TrimSpace(getenv("BRO_XIRON_IPC_SOCKET")),
		grpcSocket: strings.TrimSpace(getenv("XIRON_EXECUTOR_SOCKET")),
		readyFile: strings.TrimSpace(getenv("XIRON_EXECUTOR_READY")),
		startupTimeout: 15 * time.Second,
		shutdownTimeout: 20 * time.Second,
	}
	if cfg.rustBinary == "" { return cfg, errors.New("BRO_XIRON_RUST_HOST is required") }
	if cfg.ipcSocket == "" { return cfg, errors.New("BRO_XIRON_IPC_SOCKET is required") }
	if cfg.grpcSocket == "" { return cfg, errors.New("XIRON_EXECUTOR_SOCKET is required for the gRPC worker transport") }
	if raw := strings.TrimSpace(getenv("BRO_XIRON_RUST_ARGS")); raw != "" {
		if err := json.Unmarshal([]byte(raw), &cfg.rustArgs); err != nil { return cfg, fmt.Errorf("BRO_XIRON_RUST_ARGS must be a JSON string array: %w", err) }
	}
	if raw := strings.TrimSpace(getenv("BRO_XIRON_STARTUP_TIMEOUT")); raw != "" {
		value, err := time.ParseDuration(raw); if err != nil || value <= 0 { return cfg, errors.New("BRO_XIRON_STARTUP_TIMEOUT must be a positive duration") }; cfg.startupTimeout = value
	}
	if raw := strings.TrimSpace(getenv("BRO_XIRON_SHUTDOWN_TIMEOUT")); raw != "" {
		value, err := time.ParseDuration(raw); if err != nil || value <= 0 { return cfg, errors.New("BRO_XIRON_SHUTDOWN_TIMEOUT must be a positive duration") }; cfg.shutdownTimeout = value
	}
	if raw := strings.TrimSpace(getenv("BRO_XIRON_EVENT_BUFFER")); raw != "" {
  value, err := strconv.Atoi(raw); if err != nil || value < 0 { return cfg, errors.New("BRO_XIRON_EVENT_BUFFER must be a non-negative integer") }; cfg.eventBuffer=value
 }
 if raw := strings.TrimSpace(getenv("BRO_XIRON_MAX_CONCURRENT")); raw != "" {
		value, err := strconv.Atoi(raw); if err != nil || value < 0 { return cfg, errors.New("BRO_XIRON_MAX_CONCURRENT must be a non-negative integer") }; cfg.maxConcurrent = value
	}
	parseBool := func(key string) (bool, error) {
		raw := strings.TrimSpace(getenv(key)); if raw == "" { return false, nil }
		value, err := strconv.ParseBool(raw); if err != nil { return false, fmt.Errorf("%s must be a boolean", key) }; return value, nil
	}
	var err error
	if cfg.capabilities.Cancellation, err = parseBool("BRO_XIRON_CANCELLATION"); err != nil { return cfg, err }
	if cfg.capabilities.Suspend, err = parseBool("BRO_XIRON_SUSPEND"); err != nil { return cfg, err }
	return cfg, nil
}

func run() error {
	cfg, err := loadConfiguration(os.Getenv)
	if err != nil { return err }
	if cfg.readyFile != "" {
		if err := os.Remove(cfg.readyFile); err != nil && !errors.Is(err, os.ErrNotExist) { return fmt.Errorf("remove stale Xiron readiness file: %w", err) }
		defer os.Remove(cfg.readyFile)
	}
	command := exec.Command(cfg.rustBinary, cfg.rustArgs...)
	handler, process, err := xironhost.NewSupervisedUnixHandler(
		context.Background(), command, cfg.ipcSocket, cfg.capabilities,
		xironhost.Options{MaxConcurrentExecutions: cfg.maxConcurrent, EventSink: xironhost.NewJSONLineEventSink(os.Stderr), EventBuffer: cfg.eventBuffer}, cfg.startupTimeout,
	)
	if err != nil { return err }

	signals, stopSignals := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stopSignals()
	serveDone := make(chan error, 1)
	go func() { serveDone <- executor.Serve(handler.SDKHandler()) }()

	select {
	case serveErr := <-serveDone:
		if serveErr != nil {
			if terminateErr := process.Terminate(); terminateErr != nil { return fmt.Errorf("Xiron SDK serve failed: %v; Rust host termination failed: %w", serveErr, terminateErr) }
			return serveErr
		}
		return nil
	case <-signals.Done():
		shutdownCtx, cancel := context.WithTimeout(context.Background(), cfg.shutdownTimeout)
		defer cancel()
		if err := requestGracefulShutdown(shutdownCtx, cfg.grpcSocket, cfg.shutdownTimeout); err != nil {
			terminateErr := process.Terminate()
			if terminateErr != nil { return fmt.Errorf("signal shutdown failed: %v; Rust host termination failed: %w", err, terminateErr) }
			return fmt.Errorf("graceful Xiron shutdown after process signal: %w", err)
		}
		select {
		case serveErr := <-serveDone:
			if serveErr != nil { return fmt.Errorf("Xiron SDK shutdown after process signal: %w", serveErr) }
			return nil
		case <-shutdownCtx.Done():
			terminateErr := process.Terminate()
			if terminateErr != nil { return fmt.Errorf("worker shutdown deadline exceeded: %v; Rust host termination failed: %w", shutdownCtx.Err(), terminateErr) }
			return fmt.Errorf("worker shutdown deadline exceeded: %w", shutdownCtx.Err())
		}
	}
}

func requestGracefulShutdown(ctx context.Context, socket string, timeout time.Duration) error {
	dialCtx, cancel := context.WithTimeout(ctx, min(timeout, 3*time.Second))
	defer cancel()
	conn, err := grpc.DialContext(dialCtx, "unix://"+socket,
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithContextDialer(func(ctx context.Context, _ string) (net.Conn, error) {
			return (&net.Dialer{}).DialContext(ctx, "unix", socket)
		}), grpc.WithBlock(),
	)
	if err != nil { return fmt.Errorf("connect to worker shutdown endpoint: %w", err) }
	defer conn.Close()
	_, err = v1.NewExecutorServiceClient(conn).Shutdown(ctx, &v1.ShutdownRequest{TimeoutMs: timeout.Milliseconds()})
	if err != nil { return fmt.Errorf("request worker shutdown: %w", err) }
	return nil
}

func main() {
	if err := run(); err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(1) }
}
