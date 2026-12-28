package xironhost

import (
 "context"
 "encoding/json"
 "errors"
 "fmt"
 "io"
 "net"
 "strings"
 "sync"
 "sync/atomic"
 "time"
)

const ipcProtocolVersion uint32 = 1
const maxIPCFrameBytes = 8 * 1024 * 1024

type ipcRequest struct {
 ProtocolVersion uint32 `json:"protocol_version"`
 RequestID string `json:"request_id"`
 Operation string `json:"operation"`
 Initialize *InitializeRequest `json:"request,omitempty"`
 Context *ExecutionRequest `json:"context,omitempty"`
 Params map[string]any `json:"params,omitempty"`
 TargetRequestID string `json:"target_request_id,omitempty"`
 DrainTimeoutMS uint64 `json:"drain_timeout_ms,omitempty"`
}
type ipcResponse struct {
 Kind string `json:"kind"`
 ProtocolVersion uint32 `json:"protocol_version"`
 RequestID string `json:"request_id"`
 Response json.RawMessage `json:"response,omitempty"`
 Error string `json:"error,omitempty"`
}
type ipcHealth struct {
 Ready bool `json:"ready"`
 Message *string `json:"message,omitempty"`
 ActiveExecutions int `json:"active_executions"`
 MaxExecutions int `json:"max_executions"`
}
type ipcShutdown struct {
 Draining bool `json:"draining"`
 ActiveExecutions int `json:"active_executions"`
}

// SocketBridge is the concrete Unix-socket transport for the Rust
// XironIpcServer. It can be replaced without changing host protocol mapping.
type SocketBridge struct {
 SocketPath string
 DialTimeout time.Duration
 EnableCancellation bool
 sequence atomic.Uint64
}

func NewSocketBridge(socketPath string) (*SocketBridge,error) {
 if strings.TrimSpace(socketPath)=="" { return nil,errors.New("xiron IPC: socket path is required") }
 return &SocketBridge{SocketPath:socketPath,DialTimeout:5*time.Second},nil
}
func (b *SocketBridge) WithCancellation(enabled bool)*SocketBridge { b.SetCancellationEnabled(enabled);return b }
func (b *SocketBridge) SetCancellationEnabled(enabled bool) { b.EnableCancellation=enabled }

func (b *SocketBridge) Initialize(ctx context.Context, request InitializeRequest)(InitializeResponse,error) {
 if request.Metadata==nil { request.Metadata=map[string]string{} }
 requestID:=b.nextID("initialize")
 raw,err:=b.roundTrip(ctx,ipcRequest{ProtocolVersion:ipcProtocolVersion,RequestID:requestID,Operation:"initialize",Initialize:&request},requestID,"initialize",false)
 if err!=nil{return InitializeResponse{},err}
 var response InitializeResponse
 if err=json.Unmarshal(raw.Response,&response);err!=nil{return response,fmt.Errorf("xiron IPC: decode initialize response: %w",err)}
 if !b.EnableCancellation {
  filtered:=response.Features[:0]
  for _,feature:=range response.Features { if feature!=FeatureCancellation { filtered=append(filtered,feature) } }
  response.Features=filtered
 }
 return response,nil
}
func (b *SocketBridge) Execute(ctx context.Context, request ExecutionRequest)(ExecutionResponse,error) {
 requestID:=b.nextID("execute")
 raw,err:=b.roundTrip(ctx,ipcRequest{ProtocolVersion:ipcProtocolVersion,RequestID:requestID,Operation:"execute",Context:&request,Params:request.Params},requestID,"execute",b.EnableCancellation)
 if err!=nil{return ExecutionResponse{},err}
 var response ExecutionResponse
 if err=json.Unmarshal(raw.Response,&response);err!=nil{return response,fmt.Errorf("xiron IPC: decode execute response: %w",err)}
 return response,nil
}
func (b *SocketBridge) Health(ctx context.Context)error {
 requestID:=b.nextID("health")
 raw,err:=b.roundTrip(ctx,ipcRequest{ProtocolVersion:ipcProtocolVersion,RequestID:requestID,Operation:"health"},requestID,"health",false)
 if err!=nil{return err}
 var response ipcHealth
 if err=json.Unmarshal(raw.Response,&response);err!=nil{return fmt.Errorf("xiron IPC: decode health response: %w",err)}
 if !response.Ready { if response.Message!=nil{return fmt.Errorf("xiron IPC: not ready: %s",*response.Message)};return errors.New("xiron IPC: not ready") }
 return nil
}
func (b *SocketBridge) Shutdown(ctx context.Context)error {
 requestID:=b.nextID("shutdown")
 timeout:=uint64(30_000)
 if deadline,ok:=ctx.Deadline();ok { remaining:=time.Until(deadline);if remaining<0{remaining=0};timeout=uint64(remaining/time.Millisecond) }
 raw,err:=b.roundTrip(ctx,ipcRequest{ProtocolVersion:ipcProtocolVersion,RequestID:requestID,Operation:"shutdown",DrainTimeoutMS:timeout},requestID,"shutdown",false)
 if err!=nil{return err}
 var response ipcShutdown
 if err=json.Unmarshal(raw.Response,&response);err!=nil{return fmt.Errorf("xiron IPC: decode shutdown response: %w",err)}
 if response.Draining{return fmt.Errorf("xiron IPC: shutdown drain timed out with %d active executions",response.ActiveExecutions)}
 return nil
}
func (b *SocketBridge) nextID(operation string)string{return fmt.Sprintf("%s-%d",operation,b.sequence.Add(1))}

func (b *SocketBridge) roundTrip(ctx context.Context,request ipcRequest,requestID,expectedKind string,cancellable bool)(ipcResponse,error){
 timeout:=b.DialTimeout;if timeout<=0{timeout=5*time.Second}
 encoded,marshalErr:=json.Marshal(request)
 if marshalErr!=nil{return ipcResponse{},fmt.Errorf("xiron IPC: encode %s: %w",request.Operation,marshalErr)}
 if len(encoded)>maxIPCFrameBytes{return ipcResponse{},fmt.Errorf("xiron IPC: request frame exceeds %d bytes",maxIPCFrameBytes)}
 encoded=append(encoded,'\n')
 dialer:=net.Dialer{Timeout:timeout}
 conn,err:=dialer.DialContext(ctx,"unix",b.SocketPath)
 if err!=nil{return ipcResponse{},fmt.Errorf("xiron IPC: connect %q: %w",b.SocketPath,err)}
 defer conn.Close()
 if _,err=conn.Write(encoded);err!=nil{return ipcResponse{},fmt.Errorf("xiron IPC: send %s: %w",request.Operation,err)}
 if deadline,ok:=ctx.Deadline();ok {
  if cancellable { _=conn.SetDeadline(deadline.Add(5*time.Second)) } else { _=conn.SetDeadline(deadline) }
 }
 finished:=make(chan struct{})
 var finishOnce sync.Once
 finish:=func(){finishOnce.Do(func(){close(finished)})}
 defer finish()
 if ctx.Done()!=nil {
  go func(){
   select{
   case <-ctx.Done():
    if cancellable {
     cancel:=ipcRequest{ProtocolVersion:ipcProtocolVersion,RequestID:requestID,Operation:"cancel",TargetRequestID:requestID}
     frame,encodeErr:=json.Marshal(cancel)
     if encodeErr==nil && len(frame)<=maxIPCFrameBytes { frame=append(frame,'\n');_,_=conn.Write(frame) }
     timer:=time.NewTimer(5*time.Second);defer timer.Stop()
     select{case <-finished:case <-timer.C:_=conn.Close()}
    } else { _=conn.Close() }
   case <-finished:
   }
  }()
 }
 var response ipcResponse
 limited:=io.LimitReader(conn,maxIPCFrameBytes+1)
 if err=json.NewDecoder(limited).Decode(&response);err!=nil {
  if ctx.Err()!=nil{return response,ctx.Err()}
  return response,fmt.Errorf("xiron IPC: receive %s: %w",request.Operation,err)
 }
 finish()
 if response.ProtocolVersion!=ipcProtocolVersion{return response,fmt.Errorf("xiron IPC: unsupported response protocol version %d",response.ProtocolVersion)}
 if response.RequestID!=requestID{return response,fmt.Errorf("xiron IPC: response request_id mismatch: got %q, want %q",response.RequestID,requestID)}
 if response.Kind=="error"{return response,errors.New(response.Error)}
 if response.Kind!=expectedKind{return response,fmt.Errorf("xiron IPC: response kind mismatch: got %q, want %q",response.Kind,expectedKind)}
 return response,nil
}
