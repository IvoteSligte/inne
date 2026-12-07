pub mod source;
pub mod symbol;

pub use source::*;
pub use symbol::*;

scoped_tls::scoped_thread_local!(static CONTEXT: Context);

pub struct Context {
    pub sources: Sources,
    pub symbols: Symbols,
}

impl Context {
    pub fn new() -> Self {
        Self {
            sources: Sources::new(),
            symbols: Symbols::new(),
        }
    }

    /// Activates the context.
    /// Only inside the closure may [SymbolId::as_str], [SourceId::text], and [SourceId::filename] be used.
    pub fn with<Ret>(&self, f: impl FnOnce() -> Ret) -> Ret {
        CONTEXT.set(self, f)
    }
}
