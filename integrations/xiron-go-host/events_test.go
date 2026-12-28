package xironhost

import (
 "bytes"
 "encoding/json"
 "io"
 "strings"
 "testing"
 "time"
)

func TestJSONLineEventSinkWritesStructuredCorrelatedEvents(t *testing.T) {
 var output bytes.Buffer
 sink:=NewJSONLineEventSink(&output)
 sink.Observe(Event{Name:"execution",At:time.Date(2026,12,28,12,0,0,0,time.UTC),Duration:1500*time.Millisecond,
  ExecutionID:"exec-1",CorrelationID:"corr-1",LogicalOperationID:"logical-1",AttemptID:"attempt-2",Outcome:"failed",Error:"provider unavailable"})
 if err:=sink.LastError();err!=nil { t.Fatal(err) }
 line:=strings.TrimSpace(output.String())
 var decoded map[string]any
 if err:=json.Unmarshal([]byte(line),&decoded);err!=nil { t.Fatal(err) }
 if decoded["name"]!="execution"||decoded["correlation_id"]!="corr-1"||decoded["logical_operation_id"]!="logical-1"||decoded["duration_ns"]!=float64(1500000000) {
  t.Fatalf("event=%#v",decoded)
 }
 if strings.Contains(line,"payload") { t.Fatalf("unexpected payload data in event: %s",line) }
}

func TestJSONLineEventSinkReportsWriterFailure(t *testing.T) {
 sink:=NewJSONLineEventSink(failingWriter{})
 sink.Observe(Event{Name:"health",Outcome:"failed"})
 if sink.LastError()==nil { t.Fatal("expected writer failure") }
}
type failingWriter struct{}
func (failingWriter) Write([]byte)(int,error){return 0,io.ErrClosedPipe}
