package main

import (
	"strings"
	"testing"
	"time"
)

func TestLoadConfigurationRequiresHostAndSockets(t *testing.T) {
	values := map[string]string{}
	getenv := func(key string) string { return values[key] }
	_, err := loadConfiguration(getenv)
	if err == nil || !strings.Contains(err.Error(), "BRO_XIRON_RUST_HOST") { t.Fatalf("expected required Rust host error, got %v", err) }
	values["BRO_XIRON_RUST_HOST"] = "/opt/bro/xiron-host"
	_, err = loadConfiguration(getenv)
	if err == nil || !strings.Contains(err.Error(), "BRO_XIRON_IPC_SOCKET") { t.Fatalf("expected required IPC socket error, got %v", err) }
	values["BRO_XIRON_IPC_SOCKET"] = "/run/bro/rust.sock"
	_, err = loadConfiguration(getenv)
	if err == nil || !strings.Contains(err.Error(), "XIRON_EXECUTOR_SOCKET") { t.Fatalf("expected required SDK socket error, got %v", err) }
}

func TestLoadConfigurationParsesDeploymentSettings(t *testing.T) {
	values := map[string]string{
		"BRO_XIRON_RUST_HOST": "/opt/bro/xiron-host",
		"BRO_XIRON_RUST_ARGS": `["--config","/etc/bro/host.toml"]`,
		"BRO_XIRON_IPC_SOCKET": "/run/bro/rust.sock",
		"XIRON_EXECUTOR_SOCKET": "/run/bro/worker.sock",
		"XIRON_EXECUTOR_READY": "/run/bro/worker.ready",
		"BRO_XIRON_STARTUP_TIMEOUT": "23s",
		"BRO_XIRON_SHUTDOWN_TIMEOUT": "31s",
		"BRO_XIRON_MAX_CONCURRENT": "12",
		"BRO_XIRON_EVENT_BUFFER": "48",
		"BRO_XIRON_CANCELLATION": "true",
		"BRO_XIRON_SUSPEND": "true",
	}
	cfg, err := loadConfiguration(func(key string) string { return values[key] })
	if err != nil { t.Fatal(err) }
	if cfg.rustBinary != "/opt/bro/xiron-host" || len(cfg.rustArgs) != 2 || cfg.ipcSocket != "/run/bro/rust.sock" ||
		cfg.grpcSocket != "/run/bro/worker.sock" || cfg.readyFile != "/run/bro/worker.ready" || cfg.startupTimeout != 23*time.Second || cfg.shutdownTimeout != 31*time.Second ||
		cfg.maxConcurrent != 12 || cfg.eventBuffer != 48 || !cfg.capabilities.Cancellation || !cfg.capabilities.Suspend { t.Fatalf("unexpected configuration: %#v", cfg) }
}

func TestLoadConfigurationRejectsMalformedSettings(t *testing.T) {
	base := map[string]string{"BRO_XIRON_RUST_HOST":"host","BRO_XIRON_IPC_SOCKET":"/tmp/rust.sock","XIRON_EXECUTOR_SOCKET":"/tmp/worker.sock"}
	for key, value := range map[string]string{
		"BRO_XIRON_RUST_ARGS": `--not-json`,
		"BRO_XIRON_STARTUP_TIMEOUT": "0s",
		"BRO_XIRON_SHUTDOWN_TIMEOUT": "-1s",
		"BRO_XIRON_MAX_CONCURRENT": "-1",
		"BRO_XIRON_EVENT_BUFFER": "-2",
		"BRO_XIRON_CANCELLATION": "sometimes",
	} {
		t.Run(key, func(t *testing.T) {
			values := map[string]string{}; for k,v := range base { values[k]=v }; values[key]=value
			if _,err:=loadConfiguration(func(k string)string{return values[k]});err==nil{t.Fatalf("expected %s validation failure",key)}
		})
	}
}
