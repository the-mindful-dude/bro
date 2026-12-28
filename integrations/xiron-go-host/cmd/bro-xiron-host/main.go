package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"time"

	executor "github.com/xiron-runtime/xiron/packages/executor-sdks/golang"
	xironhost "github.com/the-mindful-dude/bro/integrations/xiron-go-host"
)

type configuration struct {
	rustBinary     string
	rustArgs       []string
	ipcSocket      string
	startupTimeout time.Duration
	maxConcurrent  int
	capabilities   xironhost.Capabilities
}

func loadConfiguration(getenv func(string) string) (configuration, error) {
	cfg := configuration{
		rustBinary:     strings.TrimSpace(getenv("BRO_XIRON_RUST_HOST")),
		ipcSocket:      strings.TrimSpace(getenv("BRO_XIRON_IPC_SOCKET")),
		startupTimeout: 15 * time.Second,
	}
	if cfg.rustBinary == "" {
		return cfg, errors.New("BRO_XIRON_RUST_HOST is required")
	}
	if cfg.ipcSocket == "" {
		return cfg, errors.New("BRO_XIRON_IPC_SOCKET is required")
	}
	if strings.TrimSpace(getenv("XIRON_EXECUTOR_SOCKET")) == "" {
		return cfg, errors.New("XIRON_EXECUTOR_SOCKET is required for the gRPC worker transport")
	}
	if raw := strings.TrimSpace(getenv("BRO_XIRON_RUST_ARGS")); raw != "" {
		if err := json.Unmarshal([]byte(raw), &cfg.rustArgs); err != nil {
			return cfg, fmt.Errorf("BRO_XIRON_RUST_ARGS must be a JSON string array: %w", err)
		}
	}
	if raw := strings.TrimSpace(getenv("BRO_XIRON_STARTUP_TIMEOUT")); raw != "" {
		value, err := time.ParseDuration(raw)
		if err != nil || value <= 0 {
			return cfg, errors.New("BRO_XIRON_STARTUP_TIMEOUT must be a positive duration")
		}
		cfg.startupTimeout = value
	}
	if raw := strings.TrimSpace(getenv("BRO_XIRON_MAX_CONCURRENT")); raw != "" {
		value, err := strconv.Atoi(raw)
		if err != nil || value < 0 {
			return cfg, errors.New("BRO_XIRON_MAX_CONCURRENT must be a non-negative integer")
		}
		cfg.maxConcurrent = value
	}
	parseBool := func(key string) (bool, error) {
		raw := strings.TrimSpace(getenv(key))
		if raw == "" {
			return false, nil
		}
		value, err := strconv.ParseBool(raw)
		if err != nil {
			return false, fmt.Errorf("%s must be a boolean", key)
		}
		return value, nil
	}
	var err error
	if cfg.capabilities.Cancellation, err = parseBool("BRO_XIRON_CANCELLATION"); err != nil {
		return cfg, err
	}
	if cfg.capabilities.Suspend, err = parseBool("BRO_XIRON_SUSPEND"); err != nil {
		return cfg, err
	}
	return cfg, nil
}

func run() error {
	cfg, err := loadConfiguration(os.Getenv)
	if err != nil {
		return err
	}
	command := exec.Command(cfg.rustBinary, cfg.rustArgs...)
	handler, process, err := xironhost.NewSupervisedUnixHandler(
		context.Background(),
		command,
		cfg.ipcSocket,
		cfg.capabilities,
		xironhost.Options{MaxConcurrentExecutions: cfg.maxConcurrent},
		cfg.startupTimeout,
	)
	if err != nil {
		return err
	}
	serveErr := executor.Serve(handler.SDKHandler())
	if serveErr != nil {
		terminateErr := process.Terminate()
		if terminateErr != nil {
			return fmt.Errorf("Xiron SDK serve failed: %v; Rust host termination failed: %w", serveErr, terminateErr)
		}
		return serveErr
	}
	return nil
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
