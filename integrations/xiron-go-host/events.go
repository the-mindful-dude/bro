package xironhost

import (
 "encoding/json"
 "errors"
 "io"
 "sync"
)

// JSONLineEventSink writes one structured JSON event per line. It is safe for
// concurrent callers; Handler normally invokes it from its bounded dispatcher.
type JSONLineEventSink struct {
 writer io.Writer
 mu sync.Mutex
 lastErr error
}

func NewJSONLineEventSink(writer io.Writer) *JSONLineEventSink {
 return &JSONLineEventSink{writer:writer}
}

func (s *JSONLineEventSink) Observe(event Event) {
 if s==nil { return }
 s.mu.Lock()
 defer s.mu.Unlock()
 if s.writer==nil { s.lastErr=errors.New("xiron host: JSON event writer is nil");return }
 encoded,err:=json.Marshal(event)
 if err!=nil { s.lastErr=err;return }
 encoded=append(encoded,'\n')
 for len(encoded)>0 {
  n,writeErr:=s.writer.Write(encoded)
  if writeErr!=nil { s.lastErr=writeErr;return }
  if n==0 { s.lastErr=io.ErrShortWrite;return }
  encoded=encoded[n:]
 }
 s.lastErr=nil
}

// LastError reports the most recent encoding or writer failure.
func (s *JSONLineEventSink) LastError() error {
 if s==nil { return errors.New("xiron host: JSON event sink is nil") }
 s.mu.Lock();defer s.mu.Unlock()
 return s.lastErr
}
