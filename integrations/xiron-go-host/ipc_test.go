package xironhost

import (
 "bufio"
 "context"
 "encoding/json"
 "io"
 "net"
 "strings"
 "path/filepath"
 "testing"
 "time"
)

func serveIPCOnce(t *testing.T,path string,handler func(ipcRequest,*json.Encoder,*bufio.Reader)){
 serveIPCMultiple(t,path,1,handler)
}
func serveIPCMultiple(t *testing.T,path string,count int,handler func(ipcRequest,*json.Encoder,*bufio.Reader)){
 t.Helper();listener,err:=net.Listen("unix",path);if err!=nil{t.Fatal(err)}
 t.Cleanup(func(){listener.Close()})
 go func(){
  for i:=0;i<count;i++ {
   conn,e:=listener.Accept();if e!=nil{return}
   reader:=bufio.NewReader(conn);decoder:=json.NewDecoder(reader);encoder:=json.NewEncoder(conn);var req ipcRequest
   if decoder.Decode(&req)==nil { handler(req,encoder,reader) }
   conn.Close()
  }
 }()
}
func TestSocketBridgeInitializeNegotiatesFeatures(t *testing.T){
 path:=filepath.Join(t.TempDir(),"bro.sock")
 serveIPCOnce(t,path,func(req ipcRequest,out *json.Encoder,_ *bufio.Reader){
  if req.Operation!="initialize"||req.Initialize.ProtocolVersion!=ProtocolV1{t.Errorf("request=%#v",req)}
  if req.Initialize.Metadata==nil { t.Error("nil metadata was not normalized to an empty object") }
  _=out.Encode(map[string]any{"kind":"initialize","protocol_version":ipcProtocolVersion,"request_id":req.RequestID,"response":InitializeResponse{ProtocolVersion:ProtocolV1,Features:[]string{FeatureCancellation,FeatureSuspend}}})
 })
 bridge,_:=NewSocketBridge(path)
 response,err:=bridge.Initialize(context.Background(),InitializeRequest{ProtocolVersion:ProtocolV1})
 if err!=nil{t.Fatal(err)}
 if len(response.Features)!=1||response.Features[0]!=FeatureSuspend{t.Fatalf("features=%v",response.Features)}
}
func TestSocketBridgeExecuteMapsResumeAndCancellationFrame(t *testing.T){
 path:=filepath.Join(t.TempDir(),"bro.sock")
 received:=make(chan ipcRequest,1)
 serveIPCOnce(t,path,func(req ipcRequest,out *json.Encoder,reader *bufio.Reader){
  received<-req
  var cancel ipcRequest
  if err:=json.NewDecoder(reader).Decode(&cancel);err!=nil{t.Errorf("read cancel: %v",err);return}
  if cancel.Operation!="cancel"||cancel.TargetRequestID!=req.RequestID{t.Errorf("cancel=%#v",cancel)}
  _=out.Encode(map[string]any{"kind":"execute","protocol_version":ipcProtocolVersion,"request_id":req.RequestID,"response":ExecutionResponse{Error:"cancelled"}})
 })
 bridge,_:=NewSocketBridge(path);bridge.WithCancellation(true)
 ctx,cancel:=context.WithCancel(context.Background())
 done:=make(chan error,1)
 go func(){_,err:=bridge.Execute(ctx,ExecutionRequest{ExecutionID:"exec",CorrelationID:"corr",AttemptID:"attempt",LogicalOperationID:"logical",TimeoutMS:10,Resume:&Resume{Cause:"signal",SignalName:"approve",DeliveryID:"delivery",Payload:map[string]any{"yes":true}}});done<-err}()
 request:=<-received
 if request.Context.LogicalOperationID!="logical"||request.Context.Resume.DeliveryID!="delivery"||request.Context.Resume.Payload["yes"]!=true{t.Fatalf("context=%#v",request.Context)}
 cancel()
 if err:=<-done;err!=nil{t.Fatal(err)}
}
func TestSocketBridgeHealthAndShutdown(t *testing.T){
 path:=filepath.Join(t.TempDir(),"bro.sock")
 serveIPCMultiple(t,path,2,func(req ipcRequest,out *json.Encoder,_ *bufio.Reader){
  switch req.Operation{
  case "health": _=out.Encode(map[string]any{"kind":"health","protocol_version":ipcProtocolVersion,"request_id":req.RequestID,"response":ipcHealth{Ready:true}})
  case "shutdown": _=out.Encode(map[string]any{"kind":"shutdown","protocol_version":ipcProtocolVersion,"request_id":req.RequestID,"response":ipcShutdown{Draining:false}})
  }
 })
 bridge,_:=NewSocketBridge(path)
 if err:=bridge.Health(context.Background());err!=nil{t.Fatal(err)}
 ctx,cancel:=context.WithTimeout(context.Background(),time.Second);defer cancel()
 if err:=bridge.Shutdown(ctx);err!=nil{t.Fatal(err)}
}

 
func TestSocketBridgeRejectsOversizedRequestBeforeDial(t *testing.T) {
 bridge,_:=NewSocketBridge(filepath.Join(t.TempDir(),"missing.sock"))
 _,err:=bridge.Execute(context.Background(),ExecutionRequest{ExecutionID:"large",Params:map[string]any{"payload":strings.Repeat("x",maxIPCFrameBytes)}})
 if err==nil||!strings.Contains(err.Error(),"exceeds") { t.Fatalf("error=%v",err) }
}
func TestSocketBridgeReturnsOnContextCancellationWithoutNegotiatedCancellation(t *testing.T) {
 path:=filepath.Join(t.TempDir(),"bro.sock")
 received:=make(chan struct{},1)
 listener,err:=net.Listen("unix",path);if err!=nil{t.Fatal(err)}
 defer listener.Close()
 go func(){conn,e:=listener.Accept();if e!=nil{return};defer conn.Close();var req ipcRequest;if json.NewDecoder(conn).Decode(&req)==nil{received<-struct{}{}};_,_=io.Copy(io.Discard,conn) }()
 bridge,_:=NewSocketBridge(path)
 ctx,cancel:=context.WithCancel(context.Background())
 done:=make(chan error,1)
 go func(){_,e:=bridge.Execute(ctx,ExecutionRequest{ExecutionID:"e",Params:map[string]any{}});done<-e}()
 <-received;cancel()
 select{case err:=<-done:if err==nil{t.Fatal("expected cancellation error")};case <-time.After(time.Second):t.Fatal("bridge did not return after context cancellation")}
}
