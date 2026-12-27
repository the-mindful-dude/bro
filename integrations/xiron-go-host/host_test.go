package xironhost

import (
 "bufio"
 "context"
 "encoding/json"
 "errors"
 "os"
 "os/exec"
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
func newHandler(t *testing.T,b *fakeBridge,c Capabilities)*Handler{t.Helper();h,e:=New(b,c);if e!=nil{t.Fatal(e)};return h}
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
 request.Params=map[string]any{"bro":map[string]any{
  "schema_version":1,
  "action":"execute",
  "plan":map[string]any{
   "version":1,
   "steps":[]any{map[string]any{
    "provider":"test",
    "request":map[string]any{
     "kind":"write",
     "inputs":[]any{map[string]any{
      "id":"resource-1","kind":"file","provider":"test",
      "location":"test://resource-1","attributes":map[string]any{},
     }},
     "parameters":map[string]any{},
     "payloads":[]any{},
     "idempotency_key":nil,
    },
   }},
  },
 }}
 output,err:=handler.execute(context.Background(),request)
 if err!=nil { t.Fatalf("execute over native IPC: %v",err) }
 if output.Error!="" { t.Fatalf("Rust adapter returned error: %s",output.Error) }
 if output.Result["engine"]!="xiron.ipc.integration-test"||output.Result["action"]!="execute" {
  t.Fatalf("unexpected result envelope: %#v",output.Result)
 }
 steps,ok:=output.Result["steps"].([]any)
 if !ok||len(steps)!=1 { t.Fatalf("steps=%#v",output.Result["steps"]) }
 step,ok:=steps[0].(map[string]any)
 if !ok { t.Fatalf("step=%#v",steps[0]) }
 metadata,ok:=step["metadata"].(map[string]any)
 if !ok { t.Fatalf("step metadata=%#v",step) }
 if key,ok:=metadata["idempotency_key"].(string);!ok||key=="" {
  t.Fatalf("delivery-aware idempotency key missing from engine result: %#v",metadata)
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
