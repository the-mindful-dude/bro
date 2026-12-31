package xironhost

import (
 "context"
 "encoding/json"
 "errors"
 "fmt"
 "strings"
 "sync"
 "time"

 executor "github.com/xiron-runtime/xiron/packages/executor-sdks/golang"
 v1 "github.com/xiron-runtime/xiron/shared/protocol/executor/v1"
 shadexec "github.com/xiron-runtime/xiron/shared/types/executor"
)

const (
 ProtocolV1 = shadexec.ProtocolV1
 FeatureCancellation = "cancellation"
 FeatureSuspend = v1.SuspendFeature
)

type Capabilities struct { Cancellation bool; Suspend bool }
type InitializeRequest struct { ProtocolVersion string `json:"protocol_version"`; Metadata map[string]string `json:"metadata"` }
type InitializeResponse struct { ProtocolVersion string `json:"protocol_version"`; Features []string `json:"features"`; Metadata map[string]string `json:"metadata"` }
type Resume struct { Cause string `json:"cause"`; SignalName string `json:"signal_name"`; DeliveryID string `json:"delivery_id"`; Payload map[string]any `json:"payload"` }
type ExecutionRequest struct {
 ExecutionID string `json:"execution_id"`
 CorrelationID string `json:"correlation_id"`
 AttemptID string `json:"attempt_id"`
 LogicalOperationID string `json:"logical_operation_id"`
 TimeoutMS int64 `json:"timeout_ms"`
 Resume *Resume `json:"resume,omitempty"`
 Params map[string]any `json:"params"`
}
type Suspend struct {
 CorrelationKey string `json:"correlation_key"`
 WaitType string `json:"wait_type"`
 ExpectedSignal string `json:"expected_signal,omitempty"`
 DeadlineUnixMS int64 `json:"deadline_unix_ms,omitempty"`
 PayloadSchema string `json:"payload_schema,omitempty"`
}
type ExecutionResponse struct {
 Result map[string]any `json:"result"`
 Error string `json:"error,omitempty"`
 Metadata map[string]string `json:"metadata,omitempty"`
 Suspend *Suspend `json:"suspend,omitempty"`
 Failure *ExecutionFailure `json:"-"`
}

const ExecutionFailureMetadataKey = "bro.execution_failure.v1"

type ExecutionFailure struct {
 Kind string `json:"kind"`
 Retry string `json:"retry"`
 StepIndex *int `json:"step_index,omitempty"`
 Provider *string `json:"provider,omitempty"`
 CompletedSteps int `json:"completed_steps"`
 Message string `json:"message"`
 Cause *string `json:"cause,omitempty"`
}

func (f *ExecutionFailure) Validate() error {
 if f==nil { return nil }
 switch f.Kind { case "cancelled","deadline_exceeded","plan_rejected","provider_execution","provider_output_rejected","engine_execution": default: return fmt.Errorf("xiron host: unsupported execution failure kind %q",f.Kind) }
 switch f.Retry { case "never","after_backoff","reconcile_before_retry": default: return fmt.Errorf("xiron host: unsupported retry disposition %q",f.Retry) }
 if f.CompletedSteps<0 { return errors.New("xiron host: execution failure completed_steps cannot be negative") }
 if f.StepIndex!=nil && *f.StepIndex<0 { return errors.New("xiron host: execution failure step_index cannot be negative") }
 if strings.TrimSpace(f.Message)=="" { return errors.New("xiron host: execution failure message is required") }
 return nil
}

func (r *ExecutionResponse) DecodeFailureMetadata() error {
 if r==nil || r.Metadata==nil { return nil }
 encoded,ok:=r.Metadata[ExecutionFailureMetadataKey]
 if !ok { return nil }
 var failure ExecutionFailure
 if err:=json.Unmarshal([]byte(encoded),&failure);err!=nil { return fmt.Errorf("xiron host: decode execution failure metadata: %w",err) }
 if err:=failure.Validate();err!=nil { return err }
 r.Failure=&failure
 return nil
}

// Bridge is the stable seam to Bro's replaceable Rust adapter. Implementations
// must honor ctx cancellation when cancellation is negotiated.
type Bridge interface {
 Initialize(context.Context, InitializeRequest) (InitializeResponse, error)
 Execute(context.Context, ExecutionRequest) (ExecutionResponse, error)
 Health(context.Context) error
 Shutdown(context.Context) error
}

type Event struct {
 Name string `json:"name"`
 At time.Time `json:"timestamp"`
 Duration time.Duration `json:"duration_ns"`
 ExecutionID string `json:"execution_id,omitempty"`
 CorrelationID string `json:"correlation_id,omitempty"`
 LogicalOperationID string `json:"logical_operation_id,omitempty"`
 AttemptID string `json:"attempt_id,omitempty"`
 Outcome string `json:"outcome"`
 Failure *ExecutionFailure `json:"failure,omitempty"`
 Error string `json:"error,omitempty"`
}
type EventSink interface { Observe(Event) }
type EventSinkFunc func(Event)
func (f EventSinkFunc) Observe(event Event) { f(event) }

type Snapshot struct {
 State string
 Initialized bool
 Draining bool
 ActiveExecutions int
 MaxConcurrentExecutions int
 AcceptedExecutions uint64
 CompletedExecutions uint64
 FailedExecutions uint64
 RejectedExecutions uint64
 StartedAt time.Time
 LastEventAt time.Time
 LastError string
 DroppedEvents uint64
 EventHistoryCapacity int
}
type Options struct {
 MaxConcurrentExecutions int
 EventSink EventSink
 EventBuffer int
 EventHistory int
}

type Handler struct {
 bridge Bridge
 capabilities Capabilities
 maxConcurrent int
 eventSink EventSink
 startedAt time.Time
 lastEventAt time.Time
 lastError string
 accepted, completed, failed, rejected, droppedEvents uint64
 events chan Event
 eventDone chan struct{}
 eventsClosed bool
 eventHistory []Event
 eventHistoryCapacity int
 mu sync.Mutex
 initialized, initializing, draining bool
 initializedResult *executor.InitializeResult
 initializeDone chan struct{}
 initializeErr error
 active int
 drained chan struct{}
 features map[string]struct{}
 shutdownRunning, shutdownComplete bool
 shutdownDone chan struct{}
 shutdownErr error
}

func New(bridge Bridge, capabilities Capabilities) (*Handler, error) {
 return NewWithOptions(bridge, capabilities, Options{})
}

func NewWithOptions(bridge Bridge, capabilities Capabilities, options Options) (*Handler, error) {
 if bridge == nil { return nil, errors.New("xiron host: bridge is required") }
 if options.MaxConcurrentExecutions < 0 { return nil, errors.New("xiron host: max concurrent executions cannot be negative") }
 if options.EventBuffer < 0 { return nil, errors.New("xiron host: event buffer cannot be negative") }
 if options.EventHistory < 0 { return nil, errors.New("xiron host: event history cannot be negative") }
 drained := make(chan struct{}); close(drained)
 handler:=&Handler{bridge:bridge, capabilities:capabilities, maxConcurrent:options.MaxConcurrentExecutions, eventSink:options.EventSink, startedAt:time.Now().UTC(), drained:drained, features:make(map[string]struct{}), eventHistoryCapacity:options.EventHistory}
 if options.EventSink!=nil {
  capacity:=options.EventBuffer
  if capacity==0 { capacity=256 }
  handler.events=make(chan Event,capacity)
  handler.eventDone=make(chan struct{})
  go handler.dispatchEvents()
 }
 return handler,nil
}

// SDKHandler returns native SDK callbacks. The SDK owns gRPC serving,
// Unix socket setup, readiness signaling, and process transport.
func (h *Handler) Snapshot() Snapshot {
 h.mu.Lock()
 defer h.mu.Unlock()
 state := "starting"
 if h.draining { state = "draining" } else if h.initialized { state = "ready" }
 if h.shutdownComplete { state = "stopped" }
 if h.lastError != "" && !h.initialized && !h.initializing { state = "failed" }
 return Snapshot{State:state, Initialized:h.initialized, Draining:h.draining,
  ActiveExecutions:h.active, MaxConcurrentExecutions:h.maxConcurrent,
  AcceptedExecutions:h.accepted, CompletedExecutions:h.completed,
  FailedExecutions:h.failed, RejectedExecutions:h.rejected,
  StartedAt:h.startedAt, LastEventAt:h.lastEventAt, LastError:h.lastError, DroppedEvents:h.droppedEvents, EventHistoryCapacity:h.eventHistoryCapacity}
}
func (h *Handler) emit(event Event) {
 event.At=time.Now().UTC()
 h.mu.Lock()
 h.lastEventAt=event.At
 if event.Error!="" { h.lastError=event.Error }
 if h.eventHistoryCapacity>0 {
  if len(h.eventHistory)==h.eventHistoryCapacity { copy(h.eventHistory,h.eventHistory[1:]);h.eventHistory[len(h.eventHistory)-1]=cloneEvent(event) } else { h.eventHistory=append(h.eventHistory,cloneEvent(event)) }
 }
 if h.events!=nil && !h.eventsClosed {
  select { case h.events<-event: default: h.droppedEvents++ }
 }
 h.mu.Unlock()
}
// RecentEvents returns a defensive copy of the bounded in-memory lifecycle history.
// A non-positive limit returns all retained events, oldest first.
func (h *Handler) RecentEvents(limit int) []Event {
 h.mu.Lock();defer h.mu.Unlock()
 start:=0
 if limit>0 && len(h.eventHistory)>limit { start=len(h.eventHistory)-limit }
 out:=make([]Event,0,len(h.eventHistory)-start)
 for _,event:=range h.eventHistory[start:] { out=append(out,cloneEvent(event)) }
 return out
}

// InspectExecution returns retained events for one Xiron execution identity.
func (h *Handler) InspectExecution(executionID string) []Event {
 if strings.TrimSpace(executionID)=="" { return nil }
 h.mu.Lock();defer h.mu.Unlock()
 out:=make([]Event,0)
 for _,event:=range h.eventHistory { if event.ExecutionID==executionID { out=append(out,cloneEvent(event)) } }
 return out
}

func cloneEvent(event Event) Event {
 if event.Failure!=nil { failure:=*event.Failure;failure.StepIndex=cloneInt(event.Failure.StepIndex);failure.Provider=cloneString(event.Failure.Provider);failure.Cause=cloneString(event.Failure.Cause);event.Failure=&failure }
 return event
}
func cloneInt(value *int)*int { if value==nil{return nil};copy:=*value;return &copy }
func cloneString(value *string)*string { if value==nil{return nil};copy:=*value;return &copy }

func (h *Handler) dispatchEvents() {
 defer close(h.eventDone)
 for event:=range h.events {
  func(){ defer func(){ _=recover() }(); h.eventSink.Observe(event) }()
 }
}

func (h *Handler) SDKHandler() executor.Handler {
 return executor.Handler{Initialize:h.initialize, ExecuteWithRequest:h.execute, Health:h.health, Shutdown:h.shutdown}
}

func (h *Handler) initialize(ctx context.Context, protocol string, metadata map[string]string) (result *executor.InitializeResult, returnedErr error) {
 startedAt:=time.Now()
 defer func(){
  event:=Event{Name:"initialize",Duration:time.Since(startedAt),Outcome:"completed"}
  if returnedErr!=nil { event.Outcome="failed";event.Error=returnedErr.Error() }
  h.emit(event)
 }()
 if protocol != ProtocolV1 { return nil, fmt.Errorf("xiron host: unsupported protocol %q", protocol) }
 for {
  h.mu.Lock()
  if h.draining { h.mu.Unlock(); return nil, errors.New("xiron host: handler is shutting down") }
  if h.initialized { result:=cloneInitializeResult(h.initializedResult); h.mu.Unlock(); return result,nil }
  if h.initializing {
   done:=h.initializeDone
   h.mu.Unlock()
   select { case <-done: case <-ctx.Done(): return nil,ctx.Err() }
   h.mu.Lock()
   err,ready,draining:=h.initializeErr,h.initialized,h.draining
   result:=cloneInitializeResult(h.initializedResult)
   h.mu.Unlock()
   if err!=nil { return nil,err }
   if ready { return result,nil }
   if draining { return nil,errors.New("xiron host: handler is shutting down") }
   continue
  }
  h.initializing=true
  h.initializeDone=make(chan struct{})
  done:=h.initializeDone
  h.mu.Unlock()

  response,err:=h.bridge.Initialize(ctx,InitializeRequest{ProtocolVersion:protocol,Metadata:cloneStrings(metadata)})
  if err==nil && response.ProtocolVersion!=ProtocolV1 {
   err=fmt.Errorf("xiron host: bridge negotiated unexpected protocol %q",response.ProtocolVersion)
  }
  features:=make(map[string]struct{})
  if err==nil {
   for _,feature:=range response.Features {
    switch feature {
    case FeatureCancellation: if h.capabilities.Cancellation { features[feature]=struct{}{} }
    case FeatureSuspend: if h.capabilities.Suspend { features[feature]=struct{}{} }
    }
   }
   if configurable,ok:=h.bridge.(interface{ SetCancellationEnabled(bool) });ok {
    _,negotiated:=features[FeatureCancellation]
    configurable.SetCancellationEnabled(negotiated)
   }
  }
  h.mu.Lock()
  if err==nil && h.draining { err=errors.New("xiron host: shutdown began during initialization") }
  if err==nil {
   h.features=features
   h.initialized=true
   h.initializedResult=&executor.InitializeResult{ProtocolVersion:ProtocolV1,Features:h.featureListLocked(),Metadata:cloneStrings(response.Metadata)}
  }
  h.initializeErr=err
  h.initializing=false
  close(done)
  result:=cloneInitializeResult(h.initializedResult)
  h.mu.Unlock()
  if err!=nil { return nil,err }
  return result,nil
 }
}

func (h *Handler) execute(ctx context.Context, request executor.ExecutionRequest) (result *executor.ExecutionResult, returnedErr error) {
 startedAt := time.Now()
 event := Event{Name:"execution", ExecutionID:request.ExecutionID, CorrelationID:request.CorrelationID,
  LogicalOperationID:request.LogicalOperationID, AttemptID:request.AttemptID}
 var typedFailure *ExecutionFailure
 defer func(){
  event.Failure=typedFailure
  event.Duration = time.Since(startedAt)
  if returnedErr != nil { event.Outcome="failed"; event.Error=returnedErr.Error() } else if result != nil && result.Error != "" { event.Outcome="rejected"; event.Error=result.Error; if typedFailure!=nil { event.Error=typedFailure.Message } } else { event.Outcome="completed" }
  h.mu.Lock()
  if event.Outcome=="completed" { h.completed++ } else if event.Outcome=="failed" { h.failed++ }
  h.mu.Unlock()
  h.emit(event)
 }()
 if err:=validateRequest(request); err!=nil { return nil,err }
 h.mu.Lock()
 if !h.initialized { h.mu.Unlock(); return nil,errors.New("xiron host: execute called before initialize") }
 if h.draining { h.mu.Unlock(); return nil,errors.New("xiron host: handler is shutting down") }
 if h.maxConcurrent>0 && h.active>=h.maxConcurrent {
  h.rejected++
  h.mu.Unlock()
  return nil,fmt.Errorf("xiron host: execution capacity exhausted (limit %d)",h.maxConcurrent)
 }
 if h.active==0 { h.drained=make(chan struct{}) }
 h.active++
 h.accepted++
 h.mu.Unlock()
 defer h.releaseExecution()
 if err:=ctx.Err(); err!=nil { return nil,err }
 mapped:=ExecutionRequest{
  ExecutionID:request.ExecutionID,CorrelationID:request.CorrelationID,AttemptID:request.AttemptID,
  LogicalOperationID:request.LogicalOperationID,TimeoutMS:request.TimeoutMs,Params:cloneMap(request.Params),
 }
 if request.Resume!=nil {
  mapped.Resume=&Resume{Cause:request.Resume.Cause,SignalName:request.Resume.SignalName,
   DeliveryID:request.Resume.DeliveryID,Payload:cloneMap(request.Resume.Payload)}
 }
 response,err:=h.bridge.Execute(ctx,mapped)
 if err!=nil { return nil,fmt.Errorf("xiron host: execute bridge: %w",err) }
 if err:=response.DecodeFailureMetadata();err!=nil { return nil,err }
 if response.Failure!=nil { typedFailure=cloneEvent(Event{Failure:response.Failure}).Failure; h.mu.Lock();h.lastError=response.Failure.Message;h.mu.Unlock() }
 if response.Suspend!=nil {
  h.mu.Lock(); _,negotiated:=h.features[FeatureSuspend]; h.mu.Unlock()
  if !negotiated { return &executor.ExecutionResult{Error:"unsupported_suspend_outcome: suspend was not negotiated"},nil }
  if err:=validateSuspend(response.Suspend); err!=nil { return &executor.ExecutionResult{Error:err.Error()},nil }
  if len(response.Result)!=0 || response.Error!="" { return &executor.ExecutionResult{Error:"invalid_suspend_outcome: suspend cannot be combined with result or error"},nil }
  return &executor.ExecutionResult{Suspend:&executor.SuspendOutcome{
   CorrelationKey:response.Suspend.CorrelationKey,WaitType:response.Suspend.WaitType,
   ExpectedSignal:response.Suspend.ExpectedSignal,DeadlineUnixMs:response.Suspend.DeadlineUnixMS,
   PayloadSchema:response.Suspend.PayloadSchema,
  }},nil
 }
 if response.Failure!=nil { h.mu.Lock();h.lastError=response.Failure.Message;h.mu.Unlock() }
 return &executor.ExecutionResult{Result:cloneMap(response.Result),Error:response.Error},nil
}

// OperationInspection is the provider's read-only reconciliation result.
// Unknown is intentionally preserved: it does not prove a mutation never committed.
type OperationInspection struct {
 Engine string `json:"engine"`
 Action string `json:"action"`
 StepIndex int `json:"step_index"`
 Operation map[string]any `json:"operation"`
 Status map[string]any `json:"status"`
}

// InspectOperation queries the configured execution engine's provider status
// using the same Xiron logical-operation and resume-delivery identity used by
// execution. It never replays the mutation.
func (h *Handler) InspectOperation(ctx context.Context, request ExecutionRequest, operation map[string]any, stepIndex int) (OperationInspection,error) {
 if stepIndex<0 { return OperationInspection{},errors.New("xiron host: inspection step_index cannot be negative") }
 if len(operation)==0 { return OperationInspection{},errors.New("xiron host: inspection operation is required") }
 request.Params=map[string]any{"bro":map[string]any{
  "schema_version":1,"action":"operation_status","operation":cloneMap(operation),"step_index":stepIndex,
 }}
 result,err:=h.execute(ctx,toSDKExecutionRequest(request))
 if err!=nil { return OperationInspection{},err }
 if result==nil { return OperationInspection{},errors.New("xiron host: operation inspection returned no result") }
 if result.Error!="" { return OperationInspection{},errors.New(result.Error) }
 engine,_:=result.Result["engine"].(string)
 action,_:=result.Result["action"].(string)
 returnedStep,ok:=result.Result["step_index"].(float64)
 if !ok || int(returnedStep)!=stepIndex { return OperationInspection{},errors.New("xiron host: operation inspection returned mismatched step_index") }
 returnedOperation,ok:=result.Result["operation"].(map[string]any)
 if !ok { return OperationInspection{},errors.New("xiron host: operation inspection omitted operation") }
 status,ok:=result.Result["status"].(map[string]any)
 if !ok { return OperationInspection{},errors.New("xiron host: operation inspection omitted provider status") }
 state,_:=status["status"].(string)
 switch state { case "unsupported","unknown","in_progress","committed","failed": default: return OperationInspection{},fmt.Errorf("xiron host: unsupported provider operation status %q",state) }
 if action!="operation_status" { return OperationInspection{},fmt.Errorf("xiron host: unexpected inspection action %q",action) }
 return OperationInspection{Engine:engine,Action:action,StepIndex:stepIndex,Operation:cloneMap(returnedOperation),Status:cloneMap(status)},nil
}

func toSDKExecutionRequest(request ExecutionRequest) executor.ExecutionRequest {
 mapped:=executor.ExecutionRequest{ExecutionID:request.ExecutionID,CorrelationID:request.CorrelationID,
  AttemptID:request.AttemptID,LogicalOperationID:request.LogicalOperationID,TimeoutMs:request.TimeoutMS,
  Params:cloneMap(request.Params)}
 if request.Resume!=nil {
  mapped.Resume=&executor.ResumeInput{Cause:request.Resume.Cause,SignalName:request.Resume.SignalName,
   DeliveryID:request.Resume.DeliveryID,Payload:cloneMap(request.Resume.Payload)}
 }
 return mapped
}

func (h *Handler) health(ctx context.Context) error {
 h.mu.Lock();ready:=h.initialized&&!h.draining;h.mu.Unlock()
 if !ready { return errors.New("xiron host: not ready") }
 if err:=ctx.Err();err!=nil { return err }
 err:=h.bridge.Health(ctx)
 event:=Event{Name:"health",Outcome:"completed"}
 if err!=nil { event.Outcome="failed";event.Error=err.Error() }
 h.emit(event)
 return err
}

func (h *Handler) shutdown(ctx context.Context) error {
 for {
  h.mu.Lock()
  h.draining=true
  if h.shutdownComplete { err:=h.shutdownErr; h.mu.Unlock(); return err }
  if h.shutdownRunning {
   done:=h.shutdownDone
   h.mu.Unlock()
   select { case <-done: continue; case <-ctx.Done(): return fmt.Errorf("xiron host: waiting for shutdown: %w",ctx.Err()) }
  }
  h.shutdownRunning=true
  shutdownStarted:=time.Now()
  h.shutdownDone=make(chan struct{})
  done:=h.shutdownDone
  initializeDone:=h.initializeDone
  initializing:=h.initializing
  drained:=h.drained
  h.mu.Unlock()

  var err error
  if initializing {
   select { case <-initializeDone: case <-ctx.Done(): err=fmt.Errorf("xiron host: waiting for initialization to finish: %w",ctx.Err()) }
  }
  if err==nil {
   select { case <-drained: case <-ctx.Done(): err=fmt.Errorf("xiron host: waiting for executions to drain: %w",ctx.Err()) }
  }
  if err==nil { err=h.bridge.Shutdown(ctx) }
  event:=Event{Name:"shutdown",Duration:time.Since(shutdownStarted),Outcome:"completed"}
  if err!=nil { event.Outcome="failed";event.Error=err.Error() }
  h.emit(event)
  if err==nil && h.eventDone!=nil {
   h.mu.Lock()
   if !h.eventsClosed { h.eventsClosed=true;close(h.events) }
   eventDone:=h.eventDone
   h.mu.Unlock()
   select { case <-eventDone: case <-ctx.Done(): err=fmt.Errorf("xiron host: waiting for telemetry drain: %w",ctx.Err()) }
  }
  h.mu.Lock()
  h.shutdownRunning=false
  h.shutdownErr=err
  h.shutdownComplete=err==nil
  close(done)
  h.mu.Unlock()
  return err
 }
}

func (h *Handler) releaseExecution() {
 h.mu.Lock();defer h.mu.Unlock();h.active--;if h.active==0 { close(h.drained) }
}
func (h *Handler) featureListLocked() []string {
 out:=make([]string,0,len(h.features))
 if _,ok:=h.features[FeatureCancellation];ok { out=append(out,FeatureCancellation) }
 if _,ok:=h.features[FeatureSuspend];ok { out=append(out,FeatureSuspend) }
 return out
}
func validateRequest(r executor.ExecutionRequest) error {
 for name,value:=range map[string]string{"execution_id":r.ExecutionID,"correlation_id":r.CorrelationID,"attempt_id":r.AttemptID,"logical_operation_id":r.LogicalOperationID} {
  if strings.TrimSpace(value)=="" { return fmt.Errorf("xiron host: %s is required",name) }
 }
 if r.TimeoutMs<0 { return errors.New("xiron host: timeout_ms cannot be negative") }
 if r.Resume==nil { return nil }
 if strings.TrimSpace(r.Resume.DeliveryID)=="" { return errors.New("xiron host: resume delivery_id is required") }
 switch r.Resume.Cause {
 case "signal": if strings.TrimSpace(r.Resume.SignalName)=="" { return errors.New("xiron host: signal resume requires signal_name") }
 case "timer","deadline": if len(r.Resume.Payload)!=0 { return errors.New("xiron host: timer/deadline resume cannot carry payload") }
 default: return fmt.Errorf("xiron host: unsupported resume cause %q",r.Resume.Cause)
 }
 return nil
}
func validateSuspend(s *Suspend) error {
 switch s.WaitType {
 case executor.WaitTypeSignal: if strings.TrimSpace(s.ExpectedSignal)=="" { return errors.New("unsupported_suspend_outcome: signal wait requires expected_signal") }
 case executor.WaitTypeTimer: if s.DeadlineUnixMS<=0 { return errors.New("unsupported_suspend_outcome: timer wait requires deadline_unix_ms > 0") }
 default: return fmt.Errorf("unsupported_suspend_outcome: invalid wait_type %q",s.WaitType)
 }
 return nil
}
func cloneStrings(in map[string]string) map[string]string { if in==nil{return nil};out:=make(map[string]string,len(in));for k,v:=range in{out[k]=v};return out }
func cloneMap(in map[string]any) map[string]any { if in==nil{return nil};out:=make(map[string]any,len(in));for k,v:=range in{out[k]=cloneValue(v)};return out }
func cloneValue(value any) any {
 switch v:=value.(type) {
 case map[string]any: return cloneMap(v)
 case []any: out:=make([]any,len(v));for i,item:=range v{out[i]=cloneValue(item)};return out
 case []byte: return append([]byte(nil),v...)
 default: return value
 }
}
func cloneInitializeResult(in *executor.InitializeResult) *executor.InitializeResult {
 if in==nil{return nil}
 return &executor.InitializeResult{ProtocolVersion:in.ProtocolVersion,Features:append([]string(nil),in.Features...),Metadata:cloneStrings(in.Metadata)}
}


// NewUnixHandler wires the native Xiron SDK callbacks to the Rust IPC server.
// Capability flags must match the Rust XironHostCapabilities used by the
// server; cancellation is disabled on the transport unless explicitly enabled.
func NewUnixHandler(socketPath string, capabilities Capabilities) (*Handler, error) {
 bridge, err := NewSocketBridge(socketPath)
 if err != nil { return nil, err }
 bridge.WithCancellation(capabilities.Cancellation)
 return New(bridge, capabilities)
}
