package main

import (
	"strings"
	"testing"
	"time"
)

func TestLoadConfigurationRequiresHostAndSocket(t *testing.T) {
	_,err:=loadConfiguration(func(string)string{return ""})
	if err==nil||!strings.Contains(err.Error(),"BRO_XIRON_RUST_HOST"){t.Fatalf("expected required Rust host error, got %v",err)}
	_,err=loadConfiguration(func(key string)string{if key=="BRO_XIRON_RUST_HOST"{return "/opt/bro/xiron-host"};return ""})
	if err==nil||!strings.Contains(err.Error(),"BRO_XIRON_IPC_SOCKET"){t.Fatalf("expected required IPC socket error, got %v",err)}
}

func TestLoadConfigurationParsesDeploymentSettings(t *testing.T) {
	values:=map[string]string{
		"BRO_XIRON_RUST_HOST":"/opt/bro/xiron-host",
		"BRO_XIRON_RUST_ARGS":`["--config","/etc/bro/host.toml"]`,
		"BRO_XIRON_IPC_SOCKET":"/run/bro/xiron.sock",
		"BRO_XIRON_STARTUP_TIMEOUT":"23s",
		"BRO_XIRON_MAX_CONCURRENT":"12",
		"BRO_XIRON_CANCELLATION":"true",
		"BRO_XIRON_SUSPEND":"true",
	}
	cfg,err:=loadConfiguration(func(key string)string{return values[key]})
	if err!=nil{t.Fatal(err)}
	if cfg.rustBinary!="/opt/bro/xiron-host"||len(cfg.rustArgs)!=2||cfg.ipcSocket!="/run/bro/xiron.sock"||cfg.startupTimeout!=23*time.Second||cfg.maxConcurrent!=12||!cfg.capabilities.Cancellation||!cfg.capabilities.Suspend{
		t.Fatalf("unexpected configuration: %#v",cfg)
	}
}

func TestLoadConfigurationRejectsUnsafeOrMalformedSettings(t *testing.T) {
	base:=map[string]string{"BRO_XIRON_RUST_HOST":"host","BRO_XIRON_IPC_SOCKET":"/tmp/host.sock"}
	for key,value:=range map[string]string{
		"BRO_XIRON_RUST_ARGS":`--not-json`,
		"BRO_XIRON_STARTUP_TIMEOUT":"0s",
		"BRO_XIRON_MAX_CONCURRENT":"-1",
		"BRO_XIRON_CANCELLATION":"sometimes",
	} {
		t.Run(key,func(t *testing.T){
			values:=map[string]string{};for k,v:=range base{values[k]=v};values[key]=value
			if _,err:=loadConfiguration(func(k string)string{return values[k]});err==nil{t.Fatalf("expected %s validation failure",key)}
		})
	}
}
