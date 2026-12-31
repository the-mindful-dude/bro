package xironhost

import (
 "bufio"
 "context"
 "encoding/json"
 "errors"
 "fmt"
 "os"
 "os/exec"
 "strings"
 "path/filepath"
 "sync"
 "testing"
 "time"
 executor "github.com/xiron-runtime/xiron/packages/executor-sdks/golang"
)

type fakeBridge struct {
 mu sync.Mutex
 init InitializeRequest
 execute ExecutionRequest
 response ExecutionResponse
 started,release chan struct{}
 shutdownCalls int
}
func(f *fakeBridge)Initialize(_ context.Context,r InitializeRequest)(InitializeResponse,error){f.mu.Lock();defer f.mu.Unlock();f.init=r;return InitializeResponse{ProtocolVersion:ProtocolV1,Features:[]string{FeatureCancellation,FeatureSuspend,"unknown"},Metadata:map[string]string{"engine":"test"}},nil}
func(f *fakeBridge)Execute(ctx context.Context,r ExecutionRequest)(ExecutionResponse,error){
 f.mu.Lock();f.execute=r;started,release,response:=f.started,f.release,f.response;f.mu.Unlock()
 if started!=nil { close(started) }
 if release!=nil { select{case <-release:case <-ctx.Done():return ExecutionResponse{},ctx.Err()} }
 return response,nil
}
func(f *fakeBridge)Health(context.Context)error{return nil}
func(f *fakeBridge)Shutdown(context.Context)error{f.mu.Lock();defer f.mu.Unlock();f.shutdownCalls++;return nil}
func newHandler(t *testing.T,b Bridge,c Capabilities)*Handler{t.Helper();h,e:=New(b,c);if e!=nil{t.Fatal(e)};return h}
func validRequest()executor.ExecutionRequest{return executor.ExecutionRequest{ExecutionID:"exec-1",CorrelationID:"corr-1",AttemptID:"attempt-2",LogicalOperationID:"logical-1",TimeoutMs:5000,Params:map[string]any{"arg":"value"}}}
func initHandler(t *testing.T,h *Handler){t.Helper();if _,e:=h.initialize(context.Background(),ProtocolV1,map[string]string{"host":"xiron"});e!=nil{t.Fatal(e)}}

func TestInitializeNegotiatesOnlyImplementedHostCapabilities(t *testing.T){
 b:=&fakeBridge{};h:=newHandler(t,b,Capabilities{Cancellation:true});r,e:=h.initialize(context.Background(),ProtocolV1,map[string]string{"host":"xiron"})
 if e!=nil{t.Fatal(e)};if len(r.Features)!=1||r.Features[0]!=FeatureCancellation{t.Fatalf("features=%v",r.Features)}
 if r.Metadata["engine"]!="test"||b.init.Metadata["host"]!="xiron"{t.Fatalf("metadata response=%v request=%v",r.Metadata,b.init.Metadata)}
}
func TestExecuteMapsFullRequestAndResumePayload(t *testing.T){
 b:=&fakeBridge{response:ExecutionResponse{Result:map[string]any{"ok":true}}};h:=newHandler(t,b,Capabilities{Cancellation:true});initHandler(t,h)
 r:=validRequest();r.Resume=&executor.ResumeInput{Cause:"signal",SignalName:"approved",DeliveryID:"delivery-7",Payload:map[string]any{"approved":true}}
 out,e:=h.execute(context.Background(),r);if e!=nil{t.Fatal(e)}
 if out.Result["ok"]!=true||b.execute.LogicalOperationID!="logical-1"||b.execute.AttemptID!="attempt-2"||b.execute.Resume.DeliveryID!="delivery-7"||b.execute.Resume.Payload["approved"]!=true{t.Fatalf("result=%#v request=%#v",out,b.execute)}
}
func TestExecuteMapsSuspendAndRejectsUnnegotiatedSuspend(t *testing.T){
 b:=&fakeBridge{response:ExecutionResponse{Suspend:&Suspend{WaitType:executor.WaitTypeSignal,ExpectedSignal:"approval"}}};h:=newHandler(t,b,Capabilities{Suspend:true});initHandler(t,h)
 out,e:=h.execute(context.Background(),validRequest());if e!=nil||out.Suspend==nil||out.Suspend.ExpectedSignal!="approval"{t.Fatalf("out=%#v err=%v",out,e)}
 b2:=&fakeBridge{response:ExecutionResponse{Suspend:&Suspend{WaitType:executor.WaitTypeSignal,ExpectedSignal:"approval"}}};h2:=newHandler(t,b2,Capabilities{});initHandler(t,h2)
 out,e=h2.execute(context.Background(),validRequest());if e!=nil||out.Error==""{t.Fatalf("out=%#v err=%v",out,e)}
}
func TestExecuteRejectsMalformedResumeAndSuspend(t *testing.T){
 b:=&fakeBridge{};h:=newHandler(t,b,Capabilities{Suspend:true});initHandler(t,h)
 r:=validRequest();r.Resume=&executor.ResumeInput{Cause:"timer",DeliveryID:"delivery",Payload:map[string]any{"unexpected":true}}
 if _,e:=h.execute(context.Background(),r);e==nil{t.Fatal("expected timer payload rejection")}
 b.response=ExecutionResponse{Suspend:&Suspend{WaitType:executor.WaitTypeTimer}}
 out,e:=h.execute(context.Background(),validRequest());if e!=nil||out.Error==""{t.Fatalf("out=%#v err=%v",out,e)}
}
func TestHealthAndShutdownDrainInFlightExecution(t *testing.T){
 started,release:=make(chan struct{}),make(chan struct{});b:=&fakeBridge{started:started,release:release,response:ExecutionResponse{Result:map[string]any{"done":true}}}
 h:=newHandler(t,b,Capabilities{});initHandler(t,h);done:=make(chan error,1)
 go func(){_,e:=h.execute(context.Background(),validRequest());done<-e}();<-started
 if e:=h.health(context.Background());e!=nil{t.Fatal(e)}
 shutdown:=make(chan error,1);go func(){shutdown<-h.shutdown(context.Background())}()
 select{case e:=<-shutdown:t.Fatalf("shutdown returned before drain: %v",e);case <-time.After(20*time.Millisecond):}
 close(release);if e:=<-done;e!=nil{t.Fatal(e)};if e:=<-shutdown;e!=nil{t.Fatal(e)}
 if b.shutdownCalls!=1{t.Fatalf("shutdown calls=%d",b.shutdownCalls)};if e:=h.health(context.Background());e==nil{t.Fatal("health should fail while draining")}
}
func TestShutdownHonorsContextDeadline(t *testing.T){
 started,release:=make(chan struct{}),make(chan struct{});b:=&fakeBridge{started:started,release:release};h:=newHandler(t,b,Capabilities{});initHandler(t,h)
 go func(){_,_=h.execute(context.Background(),validRequest())}();<-started
 ctx,cancel:=context.WithTimeout(context.Background(),20*time.Millisecond);defer cancel()
 if e:=h.shutdown(ctx);!errors.Is(e,context.DeadlineExceeded){t.Fatalf("shutdown error=%v",e)};close(release)
}
func TestExecuteRequiresInitializationAndRequestIdentity(t *testing.T){
 h:=newHandler(t,&fakeBridge{},Capabilities{});if _,e:=h.execute(context.Background(),validRequest());e==nil{t.Fatal("expected pre-initialize rejection")}
 initHandler(t,h);r:=validRequest();r.LogicalOperationID="";if _,e:=h.execute(context.Background(),r);e==nil{t.Fatal("expected missing logical operation id rejection")}
}
func TestSDKHandlerUsesOutcomeAwareCallback(t *testing.T){
 h:=newHandler(t,&fakeBridge{},Capabilities{});sdk:=h.SDKHandler()
 if sdk.Initialize==nil||sdk.ExecuteWithRequest==nil||sdk.Health==nil||sdk.Shutdown==nil||sdk.Execute!=nil{t.Fatalf("unexpected SDK handler wiring: %#v",sdk)}
}

func TestInitializeIsIdempotentAndReturnsSameMetadata(t *testing.T) {
 b:=&fakeBridge{};h:=newHandler(t,b,Capabilities{Cancellation:true})
 first:=initResult(t,h);second,err:=h.initialize(context.Background(),ProtocolV1,map[string]string{"host":"xiron"})
 if err!=nil{t.Fatal(err)}
 if first.Metadata["engine"]!=second.Metadata["engine"]||len(second.Features)!=1{t.Fatalf("first=%#v second=%#v",first,second)}
}
func initResult(t *testing.T,h *Handler)*executor.InitializeResult{t.Helper();r,e:=h.initialize(context.Background(),ProtocolV1,map[string]string{"host":"xiron"});if e!=nil{t.Fatal(e)};return r}

func TestCancellationContextReachesBridge(t *testing.T) {
 started,release:=make(chan struct{}),make(chan struct{});b:=&fakeBridge{started:started,release:release}
 h:=newHandler(t,b,Capabilities{Cancellation:true});initHandler(t,h)
 ctx,cancel:=context.WithCancel(context.Background());done:=make(chan error,1)
 go func(){_,err:=h.execute(ctx,validRequest());done<-err}()
 <-started;cancel()
 if err:=<-done;!errors.Is(err,context.Canceled){t.Fatalf("execute error=%v",err)}
}
func TestNestedRequestValuesAreCopied(t *testing.T) {
 b:=&fakeBridge{response:ExecutionResponse{Result:map[string]any{"ok":true}}};h:=newHandler(t,b,Capabilities{});initHandler(t,h)
 r:=validRequest();nested:=map[string]any{"items":[]any{map[string]any{"value":"original"}}};r.Params["nested"]=nested
 if _,err:=h.execute(context.Background(),r);err!=nil{t.Fatal(err)}
 copied:=b.execute.Params["nested"].(map[string]any)
 copied["items"].([]any)[0].(map[string]any)["value"]="changed"
 if nested["items"].([]any)[0].(map[string]any)["value"]!="original"{t.Fatal("nested request values were aliased across bridge boundary")}
}


func TestNewUnixHandlerBuildsSocketBridgeWithMatchingCancellationPolicy(t *testing.T) {
 handler, err := NewUnixHandler("/tmp/bro-xiron-test.sock", Capabilities{Cancellation:true,Suspend:true})
 if err != nil { t.Fatal(err) }
 bridge, ok := handler.bridge.(*SocketBridge)
 if !ok { t.Fatalf("bridge type=%T",handler.bridge) }
 if !bridge.EnableCancellation { t.Fatal("cancellation was not enabled on socket transport") }
 if handler.capabilities != (Capabilities{Cancellation:true,Suspend:true}) { t.Fatalf("capabilities=%#v",handler.capabilities) }
}
func TestNewUnixHandlerRejectsEmptySocketPath(t *testing.T) {
 if _,err:=NewUnixHandler("  ",Capabilities{});err==nil { t.Fatal("expected empty socket path rejection") }
}


func TestNativeGoHandlerToRustHostProcess(t *testing.T) {
 binary:=os.Getenv("BRO_XIRON_TEST_HOST_BIN")
 if binary=="" { t.Skip("BRO_XIRON_TEST_HOST_BIN is set by the cross-language CI job") }
 socketPath:=filepath.Join(t.TempDir(),"native-host.sock")
 command:=exec.Command(binary,socketPath)
 processDone:=make(chan struct{})
 var processErr error
 if err:=command.Start();err!=nil { t.Fatalf("start Rust host process: %v",err) }
 go func(){processErr=command.Wait();close(processDone)}()
 defer func(){
  select{case <-processDone:default:_=command.Process.Kill();<-processDone}
 }()
 deadline:=time.Now().Add(5*time.Second)
 var handler *Handler
 var initialized *executor.InitializeResult
 var err error
 for time.Now().Before(deadline) {
  handler,err=NewUnixHandler(socketPath,Capabilities{Cancellation:true,Suspend:true})
  if err==nil {
   ctx,cancel:=context.WithTimeout(context.Background(),time.Second)
   initialized,err=handler.initialize(ctx,ProtocolV1,map[string]string{"host":"go-integration-test"})
   cancel()
   if err==nil { break }
  }
  time.Sleep(10*time.Millisecond)
 }
 if err!=nil { t.Fatalf("initialize Rust host: %v",err) }
 if len(initialized.Features)!=2 { t.Fatalf("negotiated features=%v",initialized.Features) }
 if err:=handler.health(context.Background());err!=nil { t.Fatalf("health: %v",err) }

 request:=validRequest()
 resource:=map[string]any{"id":"records/go-rust-e2e","kind":"record","location":"memory://records/go-rust-e2e","attributes":map[string]any{}}
 operation:=map[string]any{"provider":"memory","request":map[string]any{
  "kind":"create","inputs":[]any{},"parameters":map[string]any{"resource":resource},
  "payloads":[]any{},"idempotency_key":nil,
 }}
 request.Params=map[string]any{"bro":map[string]any{
  "schema_version":1,"action":"execute",
  "plan":map[string]any{"version":1,"steps":[]any{operation}},
 }}
 output,err:=handler.execute(context.Background(),request)
 if err!=nil { t.Fatalf("execute over native IPC: %v",err) }
 if output.Error!="" { t.Fatalf("Rust adapter returned error: %s",output.Error) }
 if output.Result["engine"]!="bro.provider-engine"||output.Result["action"]!="execute" {
  t.Fatalf("unexpected result envelope: %#v",output.Result)
 }
 steps,ok:=output.Result["steps"].([]any)
 if !ok||len(steps)!=1 { t.Fatalf("steps=%#v",output.Result["steps"]) }
 step,ok:=steps[0].(map[string]any)
 if !ok { t.Fatalf("step=%#v",steps[0]) }
 resources,ok:=step["output"].([]any)
 if !ok||len(resources)!=1 { t.Fatalf("provider output=%#v",step["output"]) }
 created,ok:=resources[0].(map[string]any)
 if !ok||created["id"]!="records/go-rust-e2e"||created["provider"]!="memory" {
  t.Fatalf("unexpected real provider result: %#v",resources[0])
 }

 // Query the exact operation using the same logical identity. This verifies
 // the provider's committed idempotency record, not just key serialization.
 request.Params=map[string]any{"bro":map[string]any{
  "schema_version":1,"action":"operation_status","operation":operation,"step_index":0,
 }}
 statusOutput,err:=handler.execute(context.Background(),request)
 if err!=nil { t.Fatalf("reconcile provider status over native IPC: %v",err) }
 if statusOutput.Error!="" { t.Fatalf("provider status returned error: %s",statusOutput.Error) }
 statusResult,ok:=statusOutput.Result["status"].(map[string]any)
 if !ok { t.Fatalf("provider status envelope=%#v",statusOutput.Result) }
 status,ok:=statusResult["status"].(string)
 if !ok||status!="committed" { t.Fatalf("expected committed provider status, got %#v",statusResult) }
 reconciledOperation,ok:=statusOutput.Result["operation"].(map[string]any)
 if !ok { t.Fatalf("status operation=%#v",statusOutput.Result) }
 reconciledRequest,ok:=reconciledOperation["request"].(map[string]any)
 if !ok { t.Fatalf("status request=%#v",reconciledOperation) }
 if key,ok:=reconciledRequest["idempotency_key"].(string);!ok||key=="" {
  t.Fatalf("delivery-aware idempotency key missing: %#v",reconciledRequest)
 }

 ctx,cancel:=context.WithTimeout(context.Background(),3*time.Second)
 defer cancel()
 if err:=handler.shutdown(ctx);err!=nil { t.Fatalf("graceful SDK shutdown: %v",err) }
 select {
 case <-processDone: if processErr!=nil { t.Fatalf("Rust host process exit: %v",processErr) }
 case <-time.After(3*time.Second): t.Fatal("Rust host process did not exit after shutdown")
 }
}

func TestInitializeDisablesTransportCancellationWhenRustDoesNotNegotiateIt(t *testing.T) {
 path:=filepath.Join(t.TempDir(),"bro.sock")
 serveIPCOnce(t,path,func(req ipcRequest,out *json.Encoder,_ *bufio.Reader){
  _=out.Encode(map[string]any{"kind":"initialize","protocol_version":ipcProtocolVersion,"request_id":req.RequestID,
   "response":InitializeResponse{ProtocolVersion:ProtocolV1,Features:[]string{FeatureSuspend}}})
 })
 bridge,_:=NewSocketBridge(path);bridge.WithCancellation(true)
 handler,err:=New(bridge,Capabilities{Cancellation:true,Suspend:true})
 if err!=nil { t.Fatal(err) }
 result,err:=handler.initialize(context.Background(),ProtocolV1,nil)
 if err!=nil { t.Fatal(err) }
 if bridge.EnableCancellation { t.Fatal("transport retained cancellation despite missing Rust negotiation") }
 if len(result.Features)!=1||result.Features[0]!=FeatureSuspend { t.Fatalf("features=%v",result.Features) }
}


func TestConcurrentInitializeSharesOneBridgeNegotiation(t *testing.T) {
 b:=&blockingInitializeBridge{started:make(chan struct{}),release:make(chan struct{})}
 h:=newHandler(t,b,Capabilities{Cancellation:true})
 results:=make(chan error,2)
 go func(){_,err:=h.initialize(context.Background(),ProtocolV1,nil);results<-err}()
 <-b.started
 go func(){_,err:=h.initialize(context.Background(),ProtocolV1,nil);results<-err}()
 close(b.release)
 for i:=0;i<2;i++ { if err:=<-results;err!=nil { t.Fatal(err) } }
 if b.calls!=1 { t.Fatalf("bridge initialize calls=%d, want 1",b.calls) }
}

type blockingInitializeBridge struct {
 fakeBridge
 started chan struct{}
 release chan struct{}
 calls int
}
func(b *blockingInitializeBridge)Initialize(ctx context.Context,r InitializeRequest)(InitializeResponse,error) {
 b.calls++
 close(b.started)
 select { case <-b.release: case <-ctx.Done(): return InitializeResponse{},ctx.Err() }
 return InitializeResponse{ProtocolVersion:ProtocolV1,Features:[]string{FeatureCancellation}},nil
}

func TestExecutionAdmissionLimitRejectsBeforeBridgeDispatch(t *testing.T) {
 b:=&fakeBridge{started:make(chan struct{}),release:make(chan struct{})}
 h,err:=NewWithOptions(b,Capabilities{},Options{MaxConcurrentExecutions:1})
 if err!=nil { t.Fatal(err) }
 initHandler(t,h)
 first:=make(chan error,1)
 go func(){_,err:=h.execute(context.Background(),validRequest());first<-err}()
 <-b.started
 if _,err:=h.execute(context.Background(),validRequest());err==nil||!strings.Contains(err.Error(),"capacity exhausted") {
  t.Fatalf("expected capacity rejection, got %v",err)
 }
 close(b.release)
 if err:=<-first;err!=nil { t.Fatal(err) }
}

func TestShutdownCanRetryAfterDrainDeadlineAndIsIdempotent(t *testing.T) {
 started,release:=make(chan struct{}),make(chan struct{})
 b:=&fakeBridge{started:started,release:release}
 h:=newHandler(t,b,Capabilities{});initHandler(t,h)
 go func(){_,_=h.execute(context.Background(),validRequest())}()
 <-started
 ctx,cancel:=context.WithTimeout(context.Background(),20*time.Millisecond)
 err:=h.shutdown(ctx);cancel()
 if !errors.Is(err,context.DeadlineExceeded) { t.Fatalf("first shutdown error=%v",err) }
 close(release)
 if err:=h.shutdown(context.Background());err!=nil { t.Fatal(err) }
 if err:=h.shutdown(context.Background());err!=nil { t.Fatal(err) }
 if b.shutdownCalls!=1 { t.Fatalf("bridge shutdown calls=%d, want 1",b.shutdownCalls) }
}

func TestNewWithOptionsRejectsNegativeConcurrency(t *testing.T) {
 if _,err:=NewWithOptions(&fakeBridge{},Capabilities{},Options{MaxConcurrentExecutions:-1});err==nil {
  t.Fatal("expected negative concurrency limit rejection")
 }
}

func TestEventSinkIsBufferedAndSlowObserversCannotBlockExecution(t *testing.T) {
 initialized:=make(chan struct{})
 entered:=make(chan struct{})
 release:=make(chan struct{})
 var once sync.Once
 sink:=EventSinkFunc(func(event Event){
  if event.Name=="initialize" { close(initialized) }
  if event.Name=="execution" { once.Do(func(){close(entered)}); <-release }
 })
 bridge:=&fakeBridge{response:ExecutionResponse{Result:map[string]any{"ok":true}}}
 h,err:=NewWithOptions(bridge,Capabilities{},Options{EventSink:sink,EventBuffer:1})
 if err!=nil { t.Fatal(err) }
 initHandler(t,h)
 // Initialization telemetry must leave the single-slot queue before execution
 // telemetry is submitted; otherwise the execution event may be dropped by design.
 select { case <-initialized: case <-time.After(time.Second): t.Fatal("initialization event was not delivered") }
 if _,err:=h.execute(context.Background(),validRequest());err!=nil { t.Fatal(err) }
 select { case <-entered: case <-time.After(time.Second): t.Fatal("execution event was not delivered") }
 if _,err:=h.execute(context.Background(),validRequest());err!=nil { t.Fatalf("buffered observer blocked second execution: %v",err) }
 if _,err:=h.execute(context.Background(),validRequest());err!=nil { t.Fatalf("full observer queue blocked third execution: %v",err) }
 if dropped:=h.Snapshot().DroppedEvents;dropped==0 { t.Fatal("expected bounded telemetry queue to report dropped events") }
 close(release)
 ctx,cancel:=context.WithTimeout(context.Background(),time.Second);defer cancel()
 if err:=h.shutdown(ctx);err!=nil { t.Fatal(err) }
}

func TestNewWithOptionsRejectsNegativeEventBuffer(t *testing.T) {
 if _,err:=NewWithOptions(&fakeBridge{},Capabilities{},Options{EventBuffer:-1});err==nil {
  t.Fatal("expected negative event buffer rejection")
 }
}

func TestTypedFailureMetadataAndExecutionInspection(t *testing.T) {
 step,provider,cause:=2,"remote-store","connection closed after request submission"
 bridge:=&fakeBridge{response:ExecutionResponse{
  Error:"provider execution failed",
  Metadata:map[string]string{ExecutionFailureMetadataKey:`{"kind":"provider_execution","retry":"reconcile_before_retry","step_index":2,"provider":"remote-store","completed_steps":2,"message":"provider operation failed","cause":"connection closed after request submission"}`},
 }}
 h,err:=NewWithOptions(bridge,Capabilities{},Options{EventHistory:8})
 if err!=nil { t.Fatal(err) };initHandler(t,h)
 request:=validRequest()
 if _,err:=h.execute(context.Background(),request);err!=nil { t.Fatal(err) }
 events:=h.InspectExecution(request.ExecutionID)
 if len(events)!=1 { t.Fatalf("execution events=%#v",events) }
 failure:=events[0].Failure
 if failure==nil||failure.Kind!="provider_execution"||failure.Retry!="reconcile_before_retry"||failure.StepIndex==nil||*failure.StepIndex!=step||failure.Provider==nil||*failure.Provider!=provider||failure.CompletedSteps!=2||failure.Cause==nil||*failure.Cause!=cause {
  t.Fatalf("typed failure not retained: %#v",events[0])
 }
 if snapshot:=h.Snapshot();snapshot.LastError!="provider operation failed" { t.Fatalf("snapshot last error=%q",snapshot.LastError) }
 // Returned diagnostic values must not alias the handler's retained history.
 *events[0].Failure.Provider="mutated"
 if got:=h.InspectExecution(request.ExecutionID)[0].Failure.Provider;got==nil||*got!="remote-store" { t.Fatalf("history was mutated through inspection: %v",got) }
}

func TestExecutionHistoryIsBoundedAndFilterable(t *testing.T) {
 bridge:=&fakeBridge{response:ExecutionResponse{Result:map[string]any{"ok":true}}}
 h,err:=NewWithOptions(bridge,Capabilities{},Options{EventHistory:2})
 if err!=nil { t.Fatal(err) };initHandler(t,h)
 for i:=0;i<4;i++ { request:=validRequest();request.ExecutionID=fmt.Sprintf("execution-%d",i);if _,err:=h.execute(context.Background(),request);err!=nil { t.Fatal(err) } }
 recent:=h.RecentEvents(0)
 if len(recent)!=2||recent[0].ExecutionID!="execution-2"||recent[1].ExecutionID!="execution-3" { t.Fatalf("bounded history=%#v",recent) }
 if got:=h.RecentEvents(1);len(got)!=1||got[0].ExecutionID!="execution-3" { t.Fatalf("limited history=%#v",got) }
 if got:=h.InspectExecution("execution-0");len(got)!=0 { t.Fatalf("evicted execution unexpectedly retained: %#v",got) }
}

func TestTypedFailureMetadataRejectsUnknownRetryDisposition(t *testing.T) {
 response:=ExecutionResponse{Metadata:map[string]string{ExecutionFailureMetadataKey:`{"kind":"provider_execution","retry":"guess","completed_steps":0,"message":"failed"}`}}
 if err:=response.DecodeFailureMetadata();err==nil { t.Fatal("expected invalid retry disposition rejection") }
}

func TestNewWithOptionsRejectsNegativeEventHistory(t *testing.T) {
 if _,err:=NewWithOptions(&fakeBridge{},Capabilities{},Options{EventHistory:-1});err==nil { t.Fatal("expected negative event history rejection") }
}

func TestInspectOperationUsesReadOnlyStatusActionAndDeliveryIdentity(t *testing.T) {
 bridge:=&fakeBridge{response:ExecutionResponse{Result:map[string]any{
  "engine":"bro.provider-engine","action":"operation_status","step_index":float64(3),
  "operation":map[string]any{"provider":"memory","request":map[string]any{"kind":"create","idempotency_key":"stable-key"}},
  "status":map[string]any{"status":"committed","result":map[string]any{"resources":[]any{}}},
 }}}
 h,err:=New(bridge,Capabilities{});if err!=nil { t.Fatal(err) };initHandler(t,h)
 request:=ExecutionRequest{ExecutionID:"exec-1",CorrelationID:"corr-1",AttemptID:"attempt-2",LogicalOperationID:"logical-1",TimeoutMS:5000}
 request.Resume=&Resume{Cause:"signal",SignalName:"approval",DeliveryID:"delivery-9",Payload:map[string]any{"approved":true}}
 operation:=map[string]any{"provider":"memory","request":map[string]any{"kind":"create","parameters":map[string]any{"resource":"records/1"}}}
 inspection,err:=h.InspectOperation(context.Background(),request,operation,3)
 if err!=nil { t.Fatal(err) }
 if inspection.Status["status"]!="committed"||inspection.Engine!="bro.provider-engine"||inspection.StepIndex!=3 { t.Fatalf("inspection=%#v",inspection) }
 envelope:=bridge.execute.Params["bro"].(map[string]any)
 if envelope["action"]!="operation_status"||envelope["plan"]!=nil { t.Fatalf("inspection unexpectedly dispatched mutation: %#v",envelope) }
 if bridge.execute.Resume==nil||bridge.execute.Resume.DeliveryID!="delivery-9"||bridge.execute.LogicalOperationID!=request.LogicalOperationID { t.Fatalf("Xiron identity was not preserved: %#v",bridge.execute) }
}

func TestInspectOperationPreservesUnknownAndRejectsMalformedStatus(t *testing.T) {
 bridge:=&fakeBridge{response:ExecutionResponse{Result:map[string]any{
  "engine":"test.engine","action":"operation_status","step_index":float64(0),
  "operation":map[string]any{"provider":"objects"},
  "status":map[string]any{"status":"unknown"},
 }}}
 h,err:=New(bridge,Capabilities{});if err!=nil { t.Fatal(err) };initHandler(t,h)
 inspection,err:=h.InspectOperation(context.Background(),ExecutionRequest{ExecutionID:"exec-1",CorrelationID:"corr-1",AttemptID:"attempt-1",LogicalOperationID:"logical-1"},map[string]any{"provider":"objects"},0)
 if err!=nil { t.Fatal(err) };if inspection.Status["status"]!="unknown" { t.Fatalf("unknown status lost: %#v",inspection) }
 bridge.response.Result["status"]=map[string]any{"status":"maybe"}
 if _,err:=h.InspectOperation(context.Background(),ExecutionRequest{ExecutionID:"exec-1",CorrelationID:"corr-1",AttemptID:"attempt-1",LogicalOperationID:"logical-1"},map[string]any{"provider":"objects"},0);err==nil { t.Fatal("expected unknown status rejection") }
 if _,err:=h.InspectOperation(context.Background(),ExecutionRequest{ExecutionID:"exec-1",CorrelationID:"corr-1",AttemptID:"attempt-1",LogicalOperationID:"logical-1"},map[string]any{"provider":"objects"},-1);err==nil { t.Fatal("expected negative step rejection") }
}
