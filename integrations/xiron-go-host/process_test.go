package xironhost

import (
	"context"
	"errors"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestRustProcessHelper(t *testing.T) {
	if os.Getenv("BRO_XIRON_PROCESS_HELPER") != "1" {
		return
	}
	path := os.Getenv("BRO_XIRON_PROCESS_SOCKET")
	listener, err := net.Listen("unix", path)
	if err != nil {
		os.Exit(31)
	}
	defer listener.Close()
	for {
		connection, err := listener.Accept()
		if err != nil {
			return
		}
		_ = connection.Close()
	}
}

func TestStartRustProcessWaitsForSocketAndReapsChild(t *testing.T) {
	socket := filepath.Join(t.TempDir(), "rust-host.sock")
	command := exec.Command(os.Args[0], "-test.run=^TestRustProcessHelper$")
	command.Env = append(os.Environ(), "BRO_XIRON_PROCESS_HELPER=1", "BRO_XIRON_PROCESS_SOCKET="+socket)
	supervisor, err := StartRustProcess(context.Background(), command, socket, 3*time.Second)
	if err != nil {
		t.Fatal(err)
	}
	if err := supervisor.Terminate(); err != nil {
		t.Fatalf("terminate helper: %v", err)
	}
	if err := supervisor.Wait(context.Background()); err == nil {
		t.Fatal("expected terminated process exit status")
	}
}

func TestStartRustProcessReportsEarlyExit(t *testing.T) {
	command := exec.Command("sh", "-c", "exit 17")
	_, err := StartRustProcess(context.Background(), command, filepath.Join(t.TempDir(), "missing.sock"), time.Second)
	if err == nil || !strings.Contains(err.Error(), "exited before socket readiness") {
		t.Fatalf("expected early-exit error, got %v", err)
	}
}

func TestStartRustProcessHonorsStartupContext(t *testing.T) {
	command := exec.Command("sh", "-c", "sleep 10")
	ctx, cancel := context.WithTimeout(context.Background(), 80*time.Millisecond)
	defer cancel()
	_, err := StartRustProcess(ctx, command, filepath.Join(t.TempDir(), "missing.sock"), 5*time.Second)
	if err == nil || !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("expected startup deadline, got %v", err)
	}
}

func TestProcessSupervisorWaitHonorsContext(t *testing.T) {
	command := exec.Command("sh", "-c", "sleep 10")
	if err := command.Start(); err != nil {
		t.Fatal(err)
	}
	supervisor := &ProcessSupervisor{command: command, done: make(chan struct{})}
	go func() {
		err := command.Wait()
		supervisor.mu.Lock()
		supervisor.waitErr = err
		supervisor.mu.Unlock()
		close(supervisor.done)
	}()
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()
	if err := supervisor.Wait(ctx); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("expected wait deadline, got %v", err)
	}
	if err := supervisor.Terminate(); err != nil {
		t.Fatalf("terminate process: %v", err)
	}
	if err := supervisor.Wait(context.Background()); err == nil {
		t.Fatal("expected killed process exit status")
	}
}
