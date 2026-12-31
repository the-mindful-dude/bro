//! Request-scoped cooperative cancellation shared by the registry and BCEP transport.
//! Cancellation is monotonic: once requested, a context cannot be reset.

use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use crate::CompilerHostError;

#[derive(Debug, Clone, Default)]
pub struct CompileContext { cancelled: Arc<AtomicBool> }

impl CompileContext {
    pub fn new() -> Self { Self::default() }
    /// Requests cancellation. Returns true only for the first caller.
    pub fn cancel(&self) -> bool { !self.cancelled.swap(true, Ordering::AcqRel) }
    pub fn is_cancelled(&self) -> bool { self.cancelled.load(Ordering::Acquire) }
    pub fn check_cancelled(&self) -> Result<(), CompilerHostError> {
        if self.is_cancelled() { Err(CompilerHostError::new("BCEP_COMPILE_CANCELLED", "compilation was cancelled by the caller")) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_is_shared_monotonic_and_idempotent() {
        let context = CompileContext::new();
        let observer = context.clone();
        assert!(!observer.is_cancelled());
        assert!(context.cancel());
        assert!(!observer.cancel());
        assert_eq!(observer.check_cancelled().unwrap_err().code, "BCEP_COMPILE_CANCELLED");
    }
}
