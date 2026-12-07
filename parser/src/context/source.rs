use super::CONTEXT;

pub struct Sources(Vec<Source>);

impl Sources {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn add(&mut self, source: Source) -> SourceId {
        let len = self.0.len();
        self.0.push(source);
        SourceId(len)
    }

    pub fn find(&self, path: &str) -> Option<SourceId> {
        self.0
            .iter()
            .position(|source| source.path == path)
            .map(|index| SourceId(index))
    }

    pub fn get(&self, id: SourceId) -> Option<&Source> {
        self.0.get(id.get())
    }
}

impl std::ops::Index<SourceId> for Sources {
    type Output = Source;

    fn index(&self, index: SourceId) -> &Self::Output {
        &self.0[index.get()]
    }
}

#[derive(Clone)]
pub struct Source {
    pub path: String,
    pub text: String,
}

macros::usize_newtype! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub SourceId
}

impl SourceId {
    /// Compiler-internal value that can be used when as default source ID.
    pub const DEFAULT: Self = Self(usize::MAX);

    /// Requires an active context.
    /// Use [Context::with](crate::Context::with) to activate one.
    pub fn with<Ret>(&self, f: impl FnOnce(&Source) -> Ret) -> Ret {
        debug_assert_ne!(*self, Self::DEFAULT);
        debug_assert!(
            CONTEXT.is_set(),
            "SourceId::get used without an active context"
        );
        CONTEXT.with(|context| {
            let source = context.sources.get(*self).unwrap();
            f(source)
        })
    }
}
