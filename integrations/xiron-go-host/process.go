package xironhost

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os/exec"
	"sync"
	"time"
)

// ProcessSupervisor owns the Rust IPC host process. It deliberately does not
// configure providers or execution policy; the supplied command does that.
type ProcessSupervisor struct {
	command *exec.Cmd
	done    chan struct{}
	mu      sync.Mutex
	waitErr error
}

type supervisedBridge struct {
	Bridge
	process *ProcessSupervisor
}

func (b *supervisedBridge) Shutdown(ctx context.Context) error {
	if err := b.Bridge.Shutdown(ctx); err != nil {
		return err
	}
	return b.process.Wait(ctx)
}

// StartRustProcess starts a configured Rust Xiron IPC host and waits until its
// Unix socket accepts connections. The command's environment, arguments,
// provider configuration, and engine selection remain caller-owned.
func StartRustProcess(ctx context.Context, command *exec.Cmd, socketPath string, startupTimeout time.Duration) (*ProcessSupervisor, error) {
	if command == nil {
		return nil, errors.New("xiron host process: command is required")
	}
	if socketPath == "" {
		return nil, errors.New("xiron host process: socket path is required")
	}
	if startupTimeout <= 0 {
		return nil, errors.New("xiron host process: startup timeout must be positive")
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if err := command.Start(); err != nil {
		return nil, fmt.Errorf("xiron host process: start Rust host: %w", err)
	}

	supervisor := &ProcessSupervisor{command: command, done: make(chan struct{})}
	go func() {
		err := command.Wait()
		supervisor.mu.Lock()
		supervisor.waitErr = err
		supervisor.mu.Unlock()
		close(supervisor.done)
	}()

	deadline := time.NewTimer(startupTimeout)
	defer deadline.Stop()
	ticker := time.NewTicker(20 * time.Millisecond)
	defer ticker.Stop()
	for {
		connection, err := net.DialTimeout("unix", socketPath, 100*time.Millisecond)
		if err == nil {
			_ = connection.Close()
			return supervisor, nil
		}
		select {
		case <-supervisor.done:
			return nil, fmt.Errorf("xiron host process: Rust host exited before socket readiness: %w", supervisor.exitError())
		case <-ctx.Done():
			_ = supervisor.Terminate()
			return nil, fmt.Errorf("xiron host process: waiting for socket readiness: %w", ctx.Err())
		case <-deadline.C:
			_ = supervisor.Terminate()
			return nil, fmt.Errorf("xiron host process: socket %q was not ready within %s (last error: %v)", socketPath, startupTimeout, err)
		case <-ticker.C:
		}
	}
}

// Wait waits for the Rust process to exit and returns its exit status.
func (s *ProcessSupervisor) Wait(ctx context.Context) error {
	if s == nil {
		return errors.New("xiron host process: supervisor is nil")
	}
	select {
	case <-s.done:
		return s.exitError()
	case <-ctx.Done():
		return ctx.Err()
	}
}

// Terminate forcefully stops the child and reaps it. Use this only after the
// graceful IPC shutdown path has failed or the enclosing host is aborting.
func (s *ProcessSupervisor) Terminate() error {
	if s == nil {
		return nil
	}
	select {
	case <-s.done:
		return s.exitError()
	default:
	}
	if err := s.command.Process.Kill(); err != nil && !errors.Is(err, exec.ErrNotFound) {
		select {
		case <-s.done:
			return s.exitError()
		default:
			return fmt.Errorf("xiron host process: terminate Rust host: %w", err)
		}
	}
	<-s.done
	return nil
}

func (s *ProcessSupervisor) exitError() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.waitErr
}

// NewSupervisedUnixHandler starts the Rust host before constructing the SDK
// handler. Its Shutdown callback first drains/stops the IPC session and then
// waits for the child process to exit. The caller must still terminate the
// supervisor if executor.Serve exits abnormally without invoking Shutdown.
func NewSupervisedUnixHandler(
	ctx context.Context,
	command *exec.Cmd,
	socketPath string,
	capabilities Capabilities,
	handlerOptions Options,
	startupTimeout time.Duration,
) (*Handler, *ProcessSupervisor, error) {
	process, err := StartRustProcess(ctx, command, socketPath, startupTimeout)
	if err != nil {
		return nil, nil, err
	}
	bridge, err := NewSocketBridge(socketPath)
	if err != nil {
		_ = process.Terminate()
		return nil, nil, err
	}
	bridge.WithCancellation(capabilities.Cancellation)
	handler, err := NewWithOptions(&supervisedBridge{Bridge: bridge, process: process}, capabilities, handlerOptions)
	if err != nil {
		_ = process.Terminate()
		return nil, nil, err
	}
	return handler, process, nil
}
